//! 渲染器（**精确路径：业务代码零 unsafe**）：
//! 作用域链 + 表达式求值 + 全部标签 + 继承（extends/block 覆盖）+ include + 宏。
//! 遍历全部经 `GC::with` 嵌套闭包——对象图存活由 GC 校验，无裸指针漫游。
//! （唯一 unsafe：`Node::str_of` 读岛内缓冲，ast.rs 内集中一处。）

use crate::ast::*;
use crate::filters;
use crate::value::Value;
use goose::{nest_scope, Handle, Nest};
use std::collections::HashMap;

/// 模板集：模板名 → 编译后 Handle；宏表（名 → 定义 Handle）；block 覆盖表。
pub struct TemplateSet<'a> {
    pub nest: &'a Nest,
    pub templates: HashMap<String, Handle<Node<'a>>>,
    pub macros: HashMap<String, Handle<Node<'a>>>,
    /// 渲染中的 block 覆盖表：块名 → body 地址（子模板 extends 时收集；渲染期动态 Handle）。
    pub blocks: HashMap<String, usize>,
    pub autoescape: bool,
}

impl<'a> TemplateSet<'a> {
    pub fn new(nest: &'a Nest) -> Self {
        TemplateSet {
            nest,
            templates: HashMap::new(),
            macros: HashMap::new(),
            blocks: HashMap::new(),
            autoescape: false,
        }
    }

    /// 编译并缓存模板。
    pub fn add(&mut self, name: &str, tpl: &str) {
        let (h, macros) = nest_scope!(self.nest, |scope| {
            let mut p = crate::parser::TplParser::new(tpl, self.nest, scope);
            let root = p.parse_block();
            (root.export(), p.macros)
        });
        self.templates.insert(name.to_string(), h);
        for (mname, mh) in macros {
            self.macros.insert(mname, mh);
        }
    }

    /// 渲染命名模板。
    pub fn render(&mut self, name: &str, env: &HashMap<String, Value>) -> String {
        let h = *self.templates.get(name).expect("模板不存在");
        let mut out = String::new();
        self.render_template_with(h, env, &mut out, 0);
        out
    }

    /// 渲染模板（处理 extends 继承链）。
    fn render_template_with(
        &mut self,
        h: Handle<Node<'a>>,
        env: &HashMap<String, Value>,
        out: &mut String,
        depth: usize,
    ) {
        if depth > 32 {
            panic!("继承链过深（循环 extends？）");
        }
        // 第一遍：找 extends
        let mut parent: Option<String> = None;
        self.nest.with(&h, |gc| {
            gc.with(|root| {
                let mut blocks_buf: Vec<(String, usize)> = Vec::new();
                for child in &root.children {
                    child.with(|c| {
                        if c.tag == T_EXTENDS {
                            parent = Some(c.str_of());
                        }
                        collect_blocks(c, &mut blocks_buf);
                    });
                }
                for (name, addr) in blocks_buf {
                    self.blocks.insert(name, addr);
                }
            });
        });

        if let Some(parent_name) = parent {
            let parent_h = self
                .templates
                .get(&parent_name)
                .cloned()
                .unwrap_or_else(|| {
                    panic!("父模板不存在: {parent_name}");
                });
            self.render_template_with(parent_h, env, out, depth + 1);
        } else {
            // P5：生命周期委托——H.map 一层闭包（替代 nest.with + gc.with 两层）
            let hd: goose::H<Node<'a>> = self.nest.delegate(&h);
            let _ = hd.map(|root| {
                let mut scope = Scope::new(env.clone());
                let local_blocks = std::mem::take(&mut self.blocks);
                for child in &root.children {
                    child.with(|c| self.render_node(c, &mut scope, out));
                }
                self.blocks = local_blocks;
            });
        }
    }

    fn render_node(&mut self, n: &Node<'a>, scope: &mut Scope, out: &mut String) {
        match n.tag {
            T_TEXT => {
                if n.s == 0 && !n.children.is_empty() {
                    // 虚拟根（parse_block 产物）：展开 children
                    for c in &n.children {
                        c.with(|cc| self.render_node(cc, scope, out));
                    }
                } else {
                    out.push_str(&n.str_of());
                }
            }
            T_VAR => {
                if let Some(e) = &n.a {
                    let v = e.with(|node| eval_expr(node, scope, self));
                    out.push_str(&v.fmt());
                }
            }
            T_IF => {
                let cond =
                    n.a.as_ref()
                        .map(|e| e.with(|node| eval_expr(node, scope, self)))
                        .unwrap_or(Value::Bool(false));
                if cond.truthy() {
                    if let Some(b) = &n.b {
                        b.with(|body| self.render_node(body, scope, out));
                    }
                } else if let Some(ec) = &n.c {
                    ec.with(|c| self.render_node(c, scope, out));
                }
            }
            T_FOR => {
                let var_name = n.str_of();
                let iter =
                    n.b.as_ref()
                        .map(|e| e.with(|node| eval_expr(node, scope, self)))
                        .unwrap_or(Value::Nil);
                match iter {
                    Value::List(items) => {
                        if items.is_empty() {
                            if let Some(ec) = &n.c {
                                ec.with(|c| self.render_node(c, scope, out));
                            }
                        } else {
                            for (i, item) in items.iter().enumerate() {
                                let mut frame = HashMap::new();
                                frame.insert(var_name.clone(), item.clone());
                                let fl = map(&[
                                    ("counter", Value::Int(i as i64 + 1)),
                                    ("counter0", Value::Int(i as i64)),
                                    ("revcounter", Value::Int(items.len() as i64 - i as i64)),
                                    ("revcounter0", Value::Int(items.len() as i64 - i as i64 - 1)),
                                    ("first", Value::Bool(i == 0)),
                                    ("last", Value::Bool(i == items.len() - 1)),
                                    ("length", Value::Int(items.len() as i64)),
                                ]);
                                frame.insert("forloop".to_string(), fl);
                                scope.push(frame);
                                if let Some(b) = &n.a {
                                    b.with(|body| self.render_node(body, scope, out));
                                }
                                scope.pop();
                            }
                        }
                    }
                    _ => {
                        if let Some(ec) = &n.c {
                            ec.with(|c| self.render_node(c, scope, out));
                        }
                    }
                }
            }
            T_BLOCK => {
                let name = n.str_of();
                if let Some(&addr) = self.blocks.get(&name) {
                    if let Some(h) = self.nest.export_raw::<Node<'a>>(addr) {
                        self.nest.with(&h, |gc| {
                            gc.with(|b| self.render_node(b, scope, out));
                        });
                    }
                } else {
                    n.for_each(|c| self.render_node(c, scope, out));
                }
            }
            T_INCLUDE => {
                let name = n.str_of();
                if let Some(h) = self.templates.get(&name).copied() {
                    self.nest.with(&h, |gc| {
                        gc.with(|root| {
                            let mut s = Scope::from_frames(scope.frames.clone());
                            for child in &root.children {
                                child.with(|c| self.render_node(c, &mut s, out));
                            }
                        });
                    });
                }
            }
            T_COMMENT => {}
            T_SET => {
                if let Some(e) = &n.a {
                    let v = e.with(|node| eval_expr(node, scope, self));
                    scope.set(&n.str_of(), v);
                } else if let Some(b) = n.children.first() {
                    let mut buf = String::new();
                    b.with(|body| self.render_node(body, scope, &mut buf));
                    scope.set(&n.str_of(), Value::Str(buf));
                }
            }
            T_WITH => {
                let mut frame = HashMap::new();
                for pair in &n.children {
                    pair.with(|p| {
                        if let Some(e) = &p.a {
                            let v = e.with(|node| eval_expr(node, scope, self));
                            frame.insert(p.str_of(), v);
                        }
                    });
                }
                scope.push(frame);
                if let Some(b) = &n.a {
                    b.with(|body| self.render_node(body, scope, out));
                }
                scope.pop();
            }
            T_SPACELESS => {
                let mut buf = String::new();
                if let Some(b) = n.children.first() {
                    b.with(|body| self.render_node(body, scope, &mut buf));
                }
                out.push_str(
                    &buf.chars()
                        .filter(|c| !c.is_whitespace())
                        .collect::<String>(),
                );
            }
            T_VERBATIM => out.push_str(&n.str_of()),
            T_FILTER_BLOCK => {
                let mut buf = String::new();
                if let Some(b) = n.children.first() {
                    b.with(|body| self.render_node(body, scope, &mut buf));
                }
                let v = filters::apply(&n.str_of(), &Value::Str(buf), None);
                out.push_str(&v.fmt());
            }
            T_FIRSTOF => {
                for c in &n.children {
                    let mut found = false;
                    c.with(|e| {
                        let v = eval_expr(e, scope, self);
                        if v.truthy() {
                            out.push_str(&v.fmt());
                            found = true;
                        }
                    });
                    if found {
                        break;
                    }
                }
            }
            T_CYCLE => {
                let vals: Vec<Value> = n
                    .children
                    .iter()
                    .map(|c| c.with(|e| eval_expr(e, scope, self)))
                    .collect();
                if !vals.is_empty() {
                    let idx = scope.cycle_counter % vals.len();
                    scope.cycle_counter += 1;
                    out.push_str(&vals[idx].fmt());
                }
            }
            T_NOW => out.push_str("2026-01-01"), // 固定时间戳（两实现一致）
            T_IFCHANGED => {
                let v =
                    n.a.as_ref()
                        .map(|e| e.with(|node| eval_expr(node, scope, self)))
                        .unwrap_or(Value::Nil);
                if scope.last_ifchanged != Some(v.clone()) {
                    scope.last_ifchanged = Some(v);
                    if let Some(b) = n.children.first() {
                        b.with(|body| self.render_node(body, scope, out));
                    }
                }
            }
            T_AUTOESCAPE => {
                let old = self.autoescape;
                self.autoescape = n.op == 1;
                if let Some(b) = n.children.first() {
                    b.with(|body| self.render_node(body, scope, out));
                }
                self.autoescape = old;
            }
            T_MACRO => {} // 定义不输出
            T_MACRO_CALL => {
                let name = n.str_of();
                if let Some(&mh) = self.macros.get(&name) {
                    self.nest.with(&mh, |gc| {
                        gc.with(|def| {
                            let mut frame = HashMap::new();
                            // 参数绑定：参数名列表（def.children）↔ 实参表达式（n.children）
                            for (i, param) in def.children.iter().enumerate() {
                                let pname = param.with(|p| p.str_of());
                                let val = n
                                    .children
                                    .get(i)
                                    .map(|arg| arg.with(|e| eval_expr(e, scope, self)))
                                    .unwrap_or(Value::Nil);
                                frame.insert(pname, val);
                            }
                            scope.push(frame);
                            if let Some(body) = &def.a {
                                body.with(|b| self.render_node(b, scope, out));
                            }
                            scope.pop();
                        });
                    });
                }
            }
            T_WITHRATIO => {
                let a =
                    n.a.as_ref()
                        .map(|e| e.with(|node| eval_expr(node, scope, self)))
                        .unwrap_or(Value::Int(0));
                let b =
                    n.b.as_ref()
                        .map(|e| e.with(|node| eval_expr(node, scope, self)))
                        .unwrap_or(Value::Int(1));
                let c =
                    n.c.as_ref()
                        .map(|e| e.with(|node| eval_expr(node, scope, self)))
                        .unwrap_or(Value::Int(0));
                let denom = b.as_num();
                let ratio = if denom != 0.0 {
                    a.as_num() / denom * c.as_num()
                } else {
                    0.0
                };
                out.push_str(&(ratio as i64).to_string());
            }
            T_CSRF => {}
            _ => {}
        }
    }
}

/// 收集 block 定义（extends 时）：块名 → body 地址。
fn collect_blocks(n: &Node<'_>, out: &mut Vec<(String, usize)>) {
    match n.tag {
        T_BLOCK => {
            let name = n.str_of();
            if let Some(body) = &n.a {
                out.push((name, body.addr()));
            }
        }
        T_IF => {
            n.for_each(|c| collect_blocks(c, out));
            if let Some(ec) = &n.c {
                ec.with(|c| collect_blocks(c, out));
            }
        }
        T_FOR => n.for_each(|c| collect_blocks(c, out)),
        T_WITH | T_SPACELESS | T_FILTER_BLOCK | T_AUTOESCAPE | T_IFCHANGED => {
            n.for_each(|c| collect_blocks(c, out));
        }
        _ => {}
    }
}

// ================= 作用域链 =================

pub struct Scope {
    pub frames: Vec<HashMap<String, Value>>,
    pub cycle_counter: usize,
    pub last_ifchanged: Option<Value>,
}

impl Scope {
    pub fn new(env: HashMap<String, Value>) -> Self {
        Scope {
            frames: vec![env],
            cycle_counter: 0,
            last_ifchanged: None,
        }
    }
    pub fn from_frames(frames: Vec<HashMap<String, Value>>) -> Self {
        Scope {
            frames,
            cycle_counter: 0,
            last_ifchanged: None,
        }
    }
    pub fn push(&mut self, f: HashMap<String, Value>) {
        self.frames.push(f);
    }
    pub fn pop(&mut self) {
        self.frames.pop();
    }
    pub fn get(&self, name: &str) -> Value {
        for f in self.frames.iter().rev() {
            if let Some(v) = f.get(name) {
                return v.clone();
            }
        }
        Value::Nil
    }
    pub fn set(&mut self, name: &str, v: Value) {
        self.frames.last_mut().unwrap().insert(name.to_string(), v);
    }
}

// ================= 表达式求值（零 unsafe：嵌套 with） =================

pub fn eval_expr(n: &Node<'_>, scope: &Scope, ts: &TemplateSet<'_>) -> Value {
    match n.tag {
        E_INT => Value::Int(n.i),
        E_FLOAT => Value::Float(n.f),
        E_STR => Value::Str(n.str_of()),
        E_BOOL => Value::Bool(n.i != 0),
        E_IDENT => scope.get(&n.str_of()),
        E_ATTR => {
            let obj =
                n.a.as_ref()
                    .map(|e| e.with(|node| eval_expr(node, scope, ts)))
                    .unwrap_or(Value::Nil);
            obj.get(&n.str_of())
        }
        E_INDEX => {
            let obj =
                n.a.as_ref()
                    .map(|e| e.with(|node| eval_expr(node, scope, ts)))
                    .unwrap_or(Value::Nil);
            let idx =
                n.b.as_ref()
                    .map(|e| e.with(|node| eval_expr(node, scope, ts)))
                    .unwrap_or(Value::Nil);
            obj.get(&idx.fmt())
        }
        E_LIST => {
            let vals: Vec<Value> = n
                .children
                .iter()
                .map(|c| c.with(|e| eval_expr(e, scope, ts)))
                .collect();
            Value::List(vals)
        }
        E_BIN => {
            let l =
                n.a.as_ref()
                    .map(|e| e.with(|node| eval_expr(node, scope, ts)))
                    .unwrap_or(Value::Nil);
            let r =
                n.b.as_ref()
                    .map(|e| e.with(|node| eval_expr(node, scope, ts)))
                    .unwrap_or(Value::Nil);
            match n.op {
                OP_ADD => {
                    if let (Value::Str(a), Value::Str(b)) = (&l, &r) {
                        Value::Str(format!("{a}{b}"))
                    } else if let (Value::Int(a), Value::Int(b)) = (&l, &r) {
                        Value::Int(a + b)
                    } else if let (Value::List(a), Value::List(b)) = (&l, &r) {
                        let mut c = a.clone();
                        c.extend(b.clone());
                        Value::List(c)
                    } else {
                        Value::Float(l.as_num() + r.as_num())
                    }
                }
                OP_SUB => Value::Int(l.as_int() - r.as_int()),
                OP_MUL => Value::Int(l.as_int() * r.as_int()),
                OP_DIV => Value::Int(if r.as_int() != 0 {
                    l.as_int() / r.as_int()
                } else {
                    0
                }),
                OP_MOD => Value::Int(if r.as_int() != 0 {
                    l.as_int() % r.as_int()
                } else {
                    0
                }),
                OP_EQ => Value::Bool(l == r),
                OP_NE => Value::Bool(l != r),
                OP_LT => Value::Bool(l.as_int() < r.as_int()),
                OP_LE => Value::Bool(l.as_int() <= r.as_int()),
                OP_GT => Value::Bool(l.as_int() > r.as_int()),
                OP_GE => Value::Bool(l.as_int() >= r.as_int()),
                OP_AND => Value::Bool(l.truthy() && r.truthy()),
                OP_OR => Value::Bool(l.truthy() || r.truthy()),
                _ => Value::Nil,
            }
        }
        E_UNARY => {
            let x =
                n.a.as_ref()
                    .map(|e| e.with(|node| eval_expr(node, scope, ts)))
                    .unwrap_or(Value::Nil);
            match n.op {
                OP_NEG => match x {
                    Value::Int(v) => Value::Int(-v),
                    Value::Float(v) => Value::Float(-v),
                    _ => Value::Nil,
                },
                OP_NOT => Value::Bool(!x.truthy()),
                _ => Value::Nil,
            }
        }
        E_FILTER => {
            let x =
                n.a.as_ref()
                    .map(|e| e.with(|node| eval_expr(node, scope, ts)))
                    .unwrap_or(Value::Nil);
            let name = n.str_of();
            let arg =
                n.b.as_ref()
                    .map(|e| e.with(|node| eval_expr(node, scope, ts)));
            let r = filters::apply(&name, &x, arg.as_ref());
            if ts.autoescape && name != "safe" && name != "escape" {
                match r {
                    Value::Str(s) => Value::Str(html_escape(s)),
                    other => other,
                }
            } else {
                r
            }
        }
        _ => Value::Nil,
    }
}

fn html_escape(s: String) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

use crate::value::map;
