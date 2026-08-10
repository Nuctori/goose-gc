//! 模板解析器（精确路径）：段序列 → AST（GC 字段 + children Vec）。
//! 全部 Django/pongo2 标签。宏定义 export 成 Handle 存宏表（跨 scope 可用）。

use crate::ast::*;
use crate::expr::ExprParser;
use crate::lexer::{lex, Seg};
use goose::{Handle, Nest, GC};
use std::collections::HashMap;

pub struct TplParser<'a> {
    segs: Vec<Seg>,
    pos: usize,
    nest: &'a Nest,
    scope: &'a goose::ScopeGuard<'a>,
    /// 宏定义表（宏名 → 定义节点 Handle；渲染期从 Handle 进入遍历 body）。
    pub macros: HashMap<String, Handle<Node<'a>>>,
}

impl<'a> TplParser<'a> {
    pub fn new(tpl: &str, nest: &'a Nest, scope: &'a goose::ScopeGuard<'a>) -> Self {
        TplParser {
            segs: lex(tpl),
            pos: 0,
            nest,
            scope,
            macros: HashMap::new(),
        }
    }
    fn peek(&self) -> Option<&Seg> {
        self.segs.get(self.pos)
    }
    fn next(&mut self) -> Option<Seg> {
        let s = self.segs.get(self.pos).cloned();
        self.pos += 1;
        s
    }

    pub fn alloc_str(&self, s: &str) -> (usize, u32) {
        let len = s.len() as u32;
        (self.nest.alloc_raw_str(s) as usize, len)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn node(
        &self,
        tag: i32,
        op: i32,
        s: usize,
        slen: u32,
        a: Option<GC<'a, Node<'a>>>,
        b: Option<GC<'a, Node<'a>>>,
        c: Option<GC<'a, Node<'a>>>,
        children: Vec<GC<'a, Node<'a>>>,
    ) -> GC<'a, Node<'a>> {
        self.scope.alloc_traced(Node {
            tag,
            op,
            i: 0,
            f: 0.0,
            s,
            s_len: slen,
            a,
            b,
            c,
            children,
        })
    }

    /// 解析段序列 → 节点链表（children Vec 顺序）。
    pub fn parse_block(&mut self) -> GC<'a, Node<'a>> {
        let mut children: Vec<GC<'a, Node<'a>>> = Vec::new();
        while let Some(seg) = self.peek().cloned() {
            match seg {
                Seg::Text(t) => {
                    self.next();
                    let (p, l) = self.alloc_str(&t);
                    children.push(self.node(T_TEXT, 0, p, l, None, None, None, Vec::new()));
                }
                Seg::Var(expr) => {
                    self.next();
                    let mut ep = ExprParser::new(&expr, self.nest, self.scope);
                    let e = ep.parse();
                    children.push(self.node(T_VAR, 0, 0, 0, Some(e), None, None, Vec::new()));
                }
                Seg::Tag(tag) => {
                    let words: Vec<&str> = tag.split_whitespace().collect();
                    if words.is_empty() {
                        self.next();
                        continue;
                    }
                    // 结束/分支标签：不消费，break（留给调用方 if/for 等）
                    if matches!(
                        words[0],
                        "endif"
                            | "endfor"
                            | "endblock"
                            | "endcomment"
                            | "endset"
                            | "endwith"
                            | "endspaceless"
                            | "endfilter"
                            | "endmacro"
                            | "endifchanged"
                            | "endautoescape"
                            | "endverbatim"
                            | "else"
                            | "elif"
                            | "empty"
                    ) {
                        break;
                    }
                    self.next();
                    match words[0] {
                        "if" => {
                            let cond_src = words[1..].join(" ");
                            let mut ep = ExprParser::new(&cond_src, self.nest, self.scope);
                            let cond = ep.parse();
                            let body = self.parse_block();
                            let mut else_body: Option<GC<'a, Node<'a>>> = None;
                            loop {
                                let next_seg = self.peek().cloned();
                                let w: Vec<String> = match next_seg {
                                    Some(Seg::Tag(t)) => {
                                        let w: Vec<String> =
                                            t.split_whitespace().map(|s| s.to_string()).collect();
                                        if w.is_empty() {
                                            break;
                                        }
                                        w
                                    }
                                    _ => break,
                                };
                                match w[0].as_str() {
                                    "elif" => {
                                        self.next();
                                        let mut ep = ExprParser::new(
                                            &w[1..].join(" "),
                                            self.nest,
                                            self.scope,
                                        );
                                        let cond2 = ep.parse();
                                        let body2 = self.parse_block();
                                        let nested = self.node(
                                            T_IF,
                                            0,
                                            0,
                                            0,
                                            Some(cond2),
                                            Some(body2),
                                            None,
                                            Vec::new(),
                                        );
                                        else_body = Some(nested);
                                    }
                                    "else" => {
                                        self.next();
                                        else_body = Some(self.parse_block());
                                        break;
                                    }
                                    "endif" => {
                                        self.next();
                                        break;
                                    }
                                    _ => break,
                                }
                            }
                            children.push(self.node(
                                T_IF,
                                0,
                                0,
                                0,
                                Some(cond),
                                Some(body),
                                else_body,
                                Vec::new(),
                            ));
                        }
                        "for" => {
                            let var = words[1];
                            assert_eq!(words[2], "in", "for 语法：for x in expr");
                            let iter_src = words[3..].join(" ");
                            let mut ep = ExprParser::new(&iter_src, self.nest, self.scope);
                            let iter = ep.parse();
                            let body = self.parse_block();
                            let mut empty_body: Option<GC<'a, Node<'a>>> = None;
                            if let Some(Seg::Tag(t)) = self.peek() {
                                if t.starts_with("empty") {
                                    self.next();
                                    empty_body = Some(self.parse_block());
                                }
                            }
                            assert!(
                                matches!(self.next(), Some(Seg::Tag(t)) if t == "endfor"),
                                "缺少 endfor"
                            );
                            let (p, l) = self.alloc_str(var);
                            children.push(self.node(
                                T_FOR,
                                0,
                                p,
                                l,
                                Some(body),
                                Some(iter),
                                empty_body,
                                Vec::new(),
                            ));
                        }
                        "block" => {
                            let name = words[1];
                            let (p, l) = self.alloc_str(name);
                            let body = self.parse_block();
                            assert!(
                                matches!(self.next(), Some(Seg::Tag(t)) if t == "endblock" || t.starts_with("endblock ")),
                                "缺少 endblock"
                            );
                            children.push(self.node(
                                T_BLOCK,
                                0,
                                p,
                                l,
                                None,
                                None,
                                None,
                                vec![body],
                            ));
                        }
                        "extends" => {
                            let parent = words[1].trim_matches(|c| c == '"' || c == '\'');
                            let (p, l) = self.alloc_str(parent);
                            children.push(self.node(
                                T_EXTENDS,
                                0,
                                p,
                                l,
                                None,
                                None,
                                None,
                                Vec::new(),
                            ));
                        }
                        "include" => {
                            let name = words[1].trim_matches(|c| c == '"' || c == '\'');
                            let (p, l) = self.alloc_str(name);
                            children.push(self.node(
                                T_INCLUDE,
                                0,
                                p,
                                l,
                                None,
                                None,
                                None,
                                Vec::new(),
                            ));
                        }
                        "comment" => {
                            let _body = self.parse_block();
                            assert!(
                                matches!(self.next(), Some(Seg::Tag(t)) if t == "endcomment"),
                                "缺少 endcomment"
                            );
                            children.push(self.node(
                                T_COMMENT,
                                0,
                                0,
                                0,
                                None,
                                None,
                                None,
                                Vec::new(),
                            ));
                        }
                        "set" => {
                            let var = words[1];
                            let (p, l) = self.alloc_str(var);
                            if words.len() > 2 && words[2] == "=" {
                                let val_src = words[3..].join(" ");
                                let mut ep = ExprParser::new(&val_src, self.nest, self.scope);
                                let e = ep.parse();
                                children.push(self.node(
                                    T_SET,
                                    0,
                                    p,
                                    l,
                                    Some(e),
                                    None,
                                    None,
                                    Vec::new(),
                                ));
                            } else {
                                let body = self.parse_block();
                                assert!(
                                    matches!(self.next(), Some(Seg::Tag(t)) if t == "endset"),
                                    "缺少 endset"
                                );
                                children.push(self.node(
                                    T_SET,
                                    0,
                                    p,
                                    l,
                                    None,
                                    None,
                                    None,
                                    vec![body],
                                ));
                            }
                        }
                        "with" => {
                            // {% with a=b c=d %}...{% endwith %}（支持 a=b 无空格 / a = b 空格）
                            let mut pairs: Vec<GC<'a, Node<'a>>> = Vec::new();
                            let mut i = 1;
                            while i < words.len() {
                                let var;
                                let val_src;
                                if i + 1 < words.len() && words[i + 1] == "=" {
                                    var = words[i];
                                    val_src = words[i + 2..].join(" ");
                                } else if let Some((k, v)) = words[i].split_once('=') {
                                    var = k;
                                    val_src = v.to_string();
                                } else {
                                    break;
                                }
                                let mut ep = ExprParser::new(&val_src, self.nest, self.scope);
                                let e = ep.parse();
                                let (p, l) = self.alloc_str(var);
                                pairs.push(self.node(
                                    T_WITH_PAIR,
                                    0,
                                    p,
                                    l,
                                    Some(e),
                                    None,
                                    None,
                                    Vec::new(),
                                ));
                                i += 2;
                            }
                            let body = self.parse_block();
                            assert!(
                                matches!(self.next(), Some(Seg::Tag(t)) if t == "endwith"),
                                "缺少 endwith"
                            );
                            children.push(self.node(
                                T_WITH,
                                0,
                                0,
                                0,
                                Some(body),
                                None,
                                None,
                                pairs,
                            ));
                        }
                        "spaceless" => {
                            let body = self.parse_block();
                            assert!(
                                matches!(self.next(), Some(Seg::Tag(t)) if t == "endspaceless"),
                                "缺少 endspaceless"
                            );
                            children.push(self.node(
                                T_SPACELESS,
                                0,
                                0,
                                0,
                                None,
                                None,
                                None,
                                vec![body],
                            ));
                        }
                        "verbatim" => {
                            let mut content = String::new();
                            let mut depth = 1;
                            while let Some(seg) = self.next() {
                                match seg {
                                    Seg::Tag(t) if t == "verbatim" => depth += 1,
                                    Seg::Tag(t) if t == "endverbatim" => {
                                        depth -= 1;
                                        if depth == 0 {
                                            break;
                                        }
                                    }
                                    Seg::Text(t) => content.push_str(&t),
                                    Seg::Var(t) => content.push_str(&format!("{{{{ {t} }}}}")),
                                    Seg::Comment(_) => {}
                                    Seg::Tag(t) => content.push_str(&format!("{{% {t} %}}")),
                                }
                            }
                            let (p, l) = self.alloc_str(&content);
                            children.push(self.node(
                                T_VERBATIM,
                                0,
                                p,
                                l,
                                None,
                                None,
                                None,
                                Vec::new(),
                            ));
                        }
                        "filter" => {
                            let fname = words[1];
                            let (p, l) = self.alloc_str(fname);
                            let body = self.parse_block();
                            assert!(
                                matches!(self.next(), Some(Seg::Tag(t)) if t == "endfilter"),
                                "缺少 endfilter"
                            );
                            children.push(self.node(
                                T_FILTER_BLOCK,
                                0,
                                p,
                                l,
                                None,
                                None,
                                None,
                                vec![body],
                            ));
                        }
                        "firstof" => {
                            let mut cands: Vec<GC<'a, Node<'a>>> = Vec::new();
                            for src in &words[1..] {
                                let mut ep = ExprParser::new(src, self.nest, self.scope);
                                cands.push(ep.parse());
                            }
                            children.push(self.node(T_FIRSTOF, 0, 0, 0, None, None, None, cands));
                        }
                        "cycle" => {
                            let mut cands: Vec<GC<'a, Node<'a>>> = Vec::new();
                            for src in &words[1..] {
                                let mut ep = ExprParser::new(src, self.nest, self.scope);
                                cands.push(ep.parse());
                            }
                            children.push(self.node(T_CYCLE, 0, 0, 0, None, None, None, cands));
                        }
                        "now" => {
                            let fmt = words.get(1).map(|s| s.to_string()).unwrap_or_default();
                            let (p, l) = self.alloc_str(&fmt);
                            children.push(self.node(T_NOW, 0, p, l, None, None, None, Vec::new()));
                        }
                        "ifchanged" => {
                            let expr_src = words[1..].join(" ");
                            let mut ep = ExprParser::new(&expr_src, self.nest, self.scope);
                            let e = ep.parse();
                            let body = self.parse_block();
                            assert!(
                                matches!(self.next(), Some(Seg::Tag(t)) if t == "endifchanged"),
                                "缺少 endifchanged"
                            );
                            children.push(self.node(
                                T_IFCHANGED,
                                0,
                                0,
                                0,
                                Some(e),
                                None,
                                None,
                                vec![body],
                            ));
                        }
                        "autoescape" => {
                            let mode = words.get(1).map(|s| s.to_string()).unwrap_or_default();
                            let op = if mode == "off" { 0 } else { 1 };
                            let body = self.parse_block();
                            assert!(
                                matches!(self.next(), Some(Seg::Tag(t)) if t == "endautoescape"),
                                "缺少 endautoescape"
                            );
                            children.push(self.node(
                                T_AUTOESCAPE,
                                op,
                                0,
                                0,
                                None,
                                None,
                                None,
                                vec![body],
                            ));
                        }
                        "macro" => {
                            let name = words[1].split('(').next().unwrap_or(words[1]);
                            let args_str = tag_find_args(&tag);
                            let mut arg_names: Vec<GC<'a, Node<'a>>> = Vec::new();
                            for a in args_str.split(',') {
                                let a = a.trim().trim_matches(|c| c == '(' || c == ')');
                                if a.is_empty() {
                                    continue;
                                }
                                let (p, l) = self.alloc_str(a);
                                arg_names.push(self.node(
                                    T_MACRO,
                                    0,
                                    p,
                                    l,
                                    None,
                                    None,
                                    None,
                                    Vec::new(),
                                ));
                            }
                            let body = self.parse_block();
                            assert!(
                                matches!(self.next(), Some(Seg::Tag(t)) if t == "endmacro"),
                                "缺少 endmacro"
                            );
                            let (p, l) = self.alloc_str(name);
                            // 定义节点：body 存 a 字段，参数名列表存 children（渲染期经宏表 Handle 进入）
                            let def =
                                self.node(T_MACRO, 0, p, l, Some(body), None, None, arg_names);
                            let h = def.export();
                            self.macros.insert(name.to_string(), h);
                            // 定义节点不放入 children（export 已消费；渲染经宏表 Handle 进入）
                        }
                        "widthratio" => {
                            let srcs: Vec<&str> = words[1..]
                                .iter()
                                .map(|s| s.trim_matches(|c| c == '"' || c == '\''))
                                .collect();
                            if srcs.len() >= 3 {
                                let mut ep = ExprParser::new(srcs[0], self.nest, self.scope);
                                let a = ep.parse();
                                let mut ep = ExprParser::new(srcs[1], self.nest, self.scope);
                                let b = ep.parse();
                                let mut ep = ExprParser::new(srcs[2], self.nest, self.scope);
                                let c = ep.parse();
                                children.push(self.node(
                                    T_WITHRATIO,
                                    0,
                                    0,
                                    0,
                                    Some(a),
                                    Some(b),
                                    Some(c),
                                    Vec::new(),
                                ));
                            }
                        }
                        "templatetag" => {
                            let name = words.get(1).map(|s| s.to_string()).unwrap_or_default();
                            let val = match name.as_str() {
                                "openblock" => "{%",
                                "closeblock" => "%}",
                                "openvariable" => "{{",
                                "closevariable" => "}}",
                                "openbrace" => "{",
                                "closebrace" => "}",
                                "opencomment" => "{#",
                                "closecomment" => "#}",
                                _ => "",
                            };
                            let (p, l) = self.alloc_str(val);
                            children.push(self.node(T_TEXT, 0, p, l, None, None, None, Vec::new()));
                        }
                        "csrf_token" => {
                            children.push(self.node(T_CSRF, 0, 0, 0, None, None, None, Vec::new()));
                        }
                        "url" | "ssi" => {
                            // 简化：输出空
                            children.push(self.node(T_TEXT, 0, 0, 0, None, None, None, Vec::new()));
                        }
                        _ => {
                            // 宏调用：{% macro_name args %}
                            if self.macros.contains_key(words[0]) {
                                let mut args: Vec<GC<'a, Node<'a>>> = Vec::new();
                                for src in &words[1..] {
                                    let mut ep = ExprParser::new(src, self.nest, self.scope);
                                    args.push(ep.parse());
                                }
                                let (p, l) = self.alloc_str(words[0]);
                                children.push(self.node(
                                    T_MACRO_CALL,
                                    0,
                                    p,
                                    l,
                                    None,
                                    None,
                                    None,
                                    args,
                                ));
                            } else {
                                panic!("未知标签 {tag}");
                            }
                        }
                    }
                }
                Seg::Comment(_) => {
                    self.next();
                }
            }
        }
        // 虚拟根节点（children = 全部顶层节点）
        self.node(T_TEXT, 0, 0, 0, None, None, None, children)
    }
}

/// 从标签源码提取括号参数：name(a, b) → "a, b"
fn tag_find_args(tag: &str) -> String {
    if let Some(open) = tag.find('(') {
        if let Some(close) = tag.rfind(')') {
            return tag[open + 1..close].to_string();
        }
    }
    String::new()
}
