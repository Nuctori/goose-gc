//! GOOSE 1:1 还原示例：Go 表达式求值器（expr-lang/expr 风格）。
//!
//! 目标：证明 GOOSE 能表达真实解析器/求值器的核心——AST 对象图在 Island 内构建、
//! 裸指针字段互连（保守扫描保活）、外部驱动求值、整体销毁。
//! 与 Go 版（examples/expr-go/main.go）对同一批输入输出一致（CI 对比）。
//!
//! 运行：cargo run --release --example expr_eval

use goose::{nest_scope, Nest};
use std::collections::HashMap;

// ================= AST 节点（保守路径：裸指针字段 + alloc_with） =================

const TAG_INT: i32 = 0;
const TAG_FLOAT: i32 = 1;
const TAG_STR: i32 = 2;
const TAG_BOOL: i32 = 3;
const TAG_IDENT: i32 = 4;
const TAG_BINARY: i32 = 5;
const TAG_UNARY: i32 = 6;
const TAG_CONDITIONAL: i32 = 7;
const TAG_CALL: i32 = 8;

const OP_ADD: i32 = 0;
const OP_SUB: i32 = 1;
const OP_MUL: i32 = 2;
const OP_DIV: i32 = 3;
const OP_MOD: i32 = 4;
const OP_EQ: i32 = 5;
const OP_NE: i32 = 6;
const OP_LT: i32 = 7;
const OP_LE: i32 = 8;
const OP_GT: i32 = 9;
const OP_GE: i32 = 10;
const OP_AND: i32 = 11;
const OP_OR: i32 = 12;
const OP_NEG: i32 = 20;
const OP_NOT: i32 = 21;

/// AST 节点：定长字符串/标识符缓冲在 Island 内分配（s 指针岛内），
/// 子节点为裸指针（保守扫描从 Root 出发保活对象图）。
#[repr(C)]
struct Node {
    tag: i32,
    op: i32,    // 二元/一元操作符
    i: i64,     // 整数字面量
    f: f64,     // 浮点字面量
    s: *mut u8, // 字符串/标识符缓冲（岛内）
    s_len: u32,
    a: *mut Node,    // 一元操作数 / 二元左
    b: *mut Node,    // 二元右 / 条件真分支
    c: *mut Node,    // 条件假分支
    next: *mut Node, // 函数实参链表
}

// ================= 求值结果 =================

#[derive(Clone, PartialEq, Debug)]
enum Value {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    Nil,
}

impl Value {
    fn fmt(&self) -> String {
        match self {
            Value::Int(v) => v.to_string(),
            Value::Float(v) => format!("{v}"),
            Value::Str(v) => format!("\"{v}\""),
            Value::Bool(v) => v.to_string(),
            Value::Nil => "nil".to_string(),
        }
    }
}

// ================= Tokenizer + Pratt 解析器 =================

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    NumInt(i64),
    NumFloat(f64),
    Str(String),
    Ident(String),
    Op(&'static str),
    LParen,
    RParen,
    Comma,
    Question,
    Colon,
    End,
}

fn tokenize(src: &str) -> Vec<Tok> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' | b'\n' => i += 1,
            b'0'..=b'9' => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                    i += 1;
                }
                let tok = &src[start..i];
                if tok.contains('.') {
                    out.push(Tok::NumFloat(tok.parse().unwrap()));
                } else {
                    out.push(Tok::NumInt(tok.parse().unwrap()));
                }
            }
            b'"' => {
                i += 1;
                let start = i;
                while i < b.len() && b[i] != b'"' {
                    i += 1;
                }
                out.push(Tok::Str(src[start..i].to_string()));
                i += 1;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                out.push(Tok::Ident(src[start..i].to_string()));
            }
            b'+' => {
                out.push(Tok::Op("+"));
                i += 1;
            }
            b'-' => {
                out.push(Tok::Op("-"));
                i += 1;
            }
            b'*' => {
                out.push(Tok::Op("*"));
                i += 1;
            }
            b'/' => {
                out.push(Tok::Op("/"));
                i += 1;
            }
            b'%' => {
                out.push(Tok::Op("%"));
                i += 1;
            }
            b'=' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    out.push(Tok::Op("=="));
                    i += 2;
                } else {
                    panic!("unexpected '='");
                }
            }
            b'!' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    out.push(Tok::Op("!="));
                    i += 2;
                } else {
                    out.push(Tok::Op("!"));
                    i += 1;
                }
            }
            b'<' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    out.push(Tok::Op("<="));
                    i += 2;
                } else {
                    out.push(Tok::Op("<"));
                    i += 1;
                }
            }
            b'>' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    out.push(Tok::Op(">="));
                    i += 2;
                } else {
                    out.push(Tok::Op(">"));
                    i += 1;
                }
            }
            b'&' => {
                if i + 1 < b.len() && b[i + 1] == b'&' {
                    out.push(Tok::Op("&&"));
                    i += 2;
                } else {
                    panic!("unexpected '&'");
                }
            }
            b'|' => {
                if i + 1 < b.len() && b[i + 1] == b'|' {
                    out.push(Tok::Op("||"));
                    i += 2;
                } else {
                    panic!("unexpected '|'");
                }
            }
            b'(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            b')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            b',' => {
                out.push(Tok::Comma);
                i += 1;
            }
            b'?' => {
                out.push(Tok::Question);
                i += 1;
            }
            b':' => {
                out.push(Tok::Colon);
                i += 1;
            }
            _ => panic!("unexpected char '{}'", c as char),
        }
    }
    out.push(Tok::End);
    out
}

/// Pratt 解析：在 Island 内构建 AST（每节点 alloc_with，子节点裸指针互连）。
struct Parser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    island: &'a Nest,
    scope: &'a goose::ScopeGuard<'a>,
}

impl<'a> Parser<'a> {
    fn new(src: &str, island: &'a Nest, scope: &'a goose::ScopeGuard<'a>) -> Self {
        Parser {
            toks: tokenize(src),
            pos: 0,
            island,
            scope,
        }
    }
    fn peek(&self) -> &Tok {
        &self.toks[self.pos]
    }
    fn next(&mut self) -> Tok {
        let t = self.toks[self.pos].clone();
        self.pos += 1;
        t
    }

    fn alloc_str(&self, s: &str) -> (*mut u8, u32) {
        // 字符串缓冲在 Island 内分配（零填充，与节点一起销毁）
        let len = s.len() as u32;
        let buf = self.island.alloc_raw_str(s);
        (buf, len)
    }
    #[allow(clippy::too_many_arguments)]
    fn node(
        &self,
        tag: i32,
        op: i32,
        i: i64,
        f: f64,
        s: *mut u8,
        slen: u32,
        a: *mut Node,
        b: *mut Node,
        c: *mut Node,
        next: *mut Node,
    ) -> *mut Node {
        let gc = self
            .scope
            .alloc_with(|slot: &mut std::mem::MaybeUninit<Node>| {
                let p = slot.as_mut_ptr();
                unsafe {
                    (*p).tag = tag;
                    (*p).op = op;
                    (*p).i = i;
                    (*p).f = f;
                    (*p).s = s;
                    (*p).s_len = slen;
                    (*p).a = a;
                    (*p).b = b;
                    (*p).c = c;
                    (*p).next = next;
                }
            });
        unsafe { gc.as_ptr() }
    }

    fn parse_expr(&mut self) -> *mut Node {
        self.parse_ternary()
    }
    fn parse_ternary(&mut self) -> *mut Node {
        let cond = self.parse_binary(0);
        if *self.peek() == Tok::Question {
            self.next();
            let a = self.parse_expr();
            assert!(*self.peek() == Tok::Colon);
            self.next();
            let b = self.parse_expr();
            self.node(
                TAG_CONDITIONAL,
                0,
                0,
                0.0,
                std::ptr::null_mut(),
                0,
                cond,
                a,
                b,
                std::ptr::null_mut(),
            )
        } else {
            cond
        }
    }
    fn parse_binary(&mut self, min_prec: u8) -> *mut Node {
        let mut left = self.parse_unary();
        loop {
            let (prec, op) = match self.peek() {
                Tok::Op("||") => (1, OP_OR),
                Tok::Op("&&") => (2, OP_AND),
                Tok::Op("==") | Tok::Op("!=") => (
                    3,
                    match self.peek() {
                        Tok::Op("==") => OP_EQ,
                        _ => OP_NE,
                    },
                ),
                Tok::Op("<") | Tok::Op("<=") | Tok::Op(">") | Tok::Op(">=") => (
                    4,
                    match self.peek() {
                        Tok::Op("<") => OP_LT,
                        Tok::Op("<=") => OP_LE,
                        Tok::Op(">") => OP_GT,
                        _ => OP_GE,
                    },
                ),
                Tok::Op("+") | Tok::Op("-") => (
                    5,
                    match self.peek() {
                        Tok::Op("+") => OP_ADD,
                        _ => OP_SUB,
                    },
                ),
                Tok::Op("*") | Tok::Op("/") | Tok::Op("%") => (
                    6,
                    match self.peek() {
                        Tok::Op("*") => OP_MUL,
                        Tok::Op("/") => OP_DIV,
                        _ => OP_MOD,
                    },
                ),
                _ => break,
            };
            if prec < min_prec {
                break;
            }
            self.next();
            let right = self.parse_binary(prec + 1);
            left = self.node(
                TAG_BINARY,
                op,
                0,
                0.0,
                std::ptr::null_mut(),
                0,
                left,
                right,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
        left
    }
    fn parse_unary(&mut self) -> *mut Node {
        match self.peek() {
            Tok::Op("-") => {
                self.next();
                let x = self.parse_unary();
                self.node(
                    TAG_UNARY,
                    OP_NEG,
                    0,
                    0.0,
                    std::ptr::null_mut(),
                    0,
                    x,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            }
            Tok::Op("!") => {
                self.next();
                let x = self.parse_unary();
                self.node(
                    TAG_UNARY,
                    OP_NOT,
                    0,
                    0.0,
                    std::ptr::null_mut(),
                    0,
                    x,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            }
            _ => self.parse_primary(),
        }
    }
    fn parse_primary(&mut self) -> *mut Node {
        match self.next() {
            Tok::NumInt(v) => self.node(
                TAG_INT,
                0,
                v,
                0.0,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ),
            Tok::NumFloat(v) => self.node(
                TAG_FLOAT,
                0,
                0,
                v,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ),
            Tok::Str(s) => {
                let (p, l) = self.alloc_str(&s);
                self.node(
                    TAG_STR,
                    0,
                    0,
                    0.0,
                    p,
                    l,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            }
            Tok::Ident(name) => {
                if name == "true" {
                    return self.node(
                        TAG_BOOL,
                        0,
                        1,
                        0.0,
                        std::ptr::null_mut(),
                        0,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    );
                }
                if name == "false" {
                    return self.node(
                        TAG_BOOL,
                        0,
                        0,
                        0.0,
                        std::ptr::null_mut(),
                        0,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    );
                }
                if *self.peek() == Tok::LParen {
                    // 函数调用
                    self.next();
                    let mut head: *mut Node = std::ptr::null_mut();
                    let mut tail: *mut Node = std::ptr::null_mut();
                    if *self.peek() != Tok::RParen {
                        loop {
                            let arg = self.parse_expr();
                            let cell = self.node(
                                TAG_IDENT,
                                0,
                                0,
                                0.0,
                                std::ptr::null_mut(),
                                0,
                                arg,
                                std::ptr::null_mut(),
                                std::ptr::null_mut(),
                                std::ptr::null_mut(),
                            );
                            unsafe {
                                (*cell).tag = TAG_IDENT;
                                (*cell).s = std::ptr::null_mut();
                            } // cell 只是链表节点
                            if head.is_null() {
                                head = cell;
                            } else {
                                unsafe {
                                    (*tail).next = cell;
                                }
                            }
                            tail = cell;
                            if *self.peek() == Tok::Comma {
                                self.next();
                            } else {
                                break;
                            }
                        }
                    }
                    assert!(*self.peek() == Tok::RParen);
                    self.next();
                    let (p, l) = self.alloc_str(&name);
                    self.node(
                        TAG_CALL,
                        0,
                        0,
                        0.0,
                        p,
                        l,
                        head,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    )
                } else {
                    let (p, l) = self.alloc_str(&name);
                    self.node(
                        TAG_IDENT,
                        0,
                        0,
                        0.0,
                        p,
                        l,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    )
                }
            }
            Tok::LParen => {
                let e = self.parse_expr();
                assert!(*self.peek() == Tok::RParen);
                self.next();
                e
            }
            t => panic!("unexpected token {t:?}"),
        }
    }
}

// ================= 求值器（外部驱动，经 Handle 进入） =================

fn eval(node: *mut Node, env: &HashMap<String, Value>) -> Value {
    unsafe {
        let n = &*node;
        match n.tag {
            TAG_INT => Value::Int(n.i),
            TAG_FLOAT => Value::Float(n.f),
            TAG_STR => Value::Str(
                String::from_utf8_lossy(std::slice::from_raw_parts(n.s, n.s_len as usize))
                    .into_owned(),
            ),
            TAG_BOOL => Value::Bool(n.i != 0),
            TAG_IDENT => {
                let name =
                    String::from_utf8_lossy(std::slice::from_raw_parts(n.s, n.s_len as usize))
                        .into_owned();
                env.get(&name).cloned().unwrap_or(Value::Nil)
            }
            TAG_BINARY => {
                let l = eval(n.a, env);
                let r = eval(n.b, env);
                match n.op {
                    OP_ADD => arith_bin(n.op, &l, &r),
                    OP_SUB => arith_bin(n.op, &l, &r),
                    OP_MUL => arith_bin(n.op, &l, &r),
                    OP_DIV => arith_bin(n.op, &l, &r),
                    OP_MOD => match (l, r) {
                        (Value::Int(a), Value::Int(b)) => Value::Int(a % b),
                        _ => panic!("type error"),
                    },
                    OP_EQ => Value::Bool(l == r),
                    OP_NE => Value::Bool(l != r),
                    OP_LT => Value::Bool(cmp_lt(&l, &r)),
                    OP_LE => Value::Bool(!cmp_lt(&r, &l)),
                    OP_GT => Value::Bool(cmp_lt(&r, &l)),
                    OP_GE => Value::Bool(!cmp_lt(&l, &r)),
                    OP_AND => Value::Bool(truthy(&l) && truthy(&r)),
                    OP_OR => Value::Bool(truthy(&l) || truthy(&r)),
                    _ => panic!("unknown op"),
                }
            }
            TAG_UNARY => {
                let x = eval(n.a, env);
                match n.op {
                    OP_NEG => match x {
                        Value::Int(v) => Value::Int(-v),
                        Value::Float(v) => Value::Float(-v),
                        _ => panic!("type error"),
                    },
                    OP_NOT => Value::Bool(!truthy(&x)),
                    _ => panic!("unknown unary"),
                }
            }
            TAG_CONDITIONAL => {
                let c = eval(n.a, env);
                if truthy(&c) {
                    eval(n.b, env)
                } else {
                    eval(n.c, env)
                }
            }
            TAG_CALL => {
                let name =
                    String::from_utf8_lossy(std::slice::from_raw_parts(n.s, n.s_len as usize))
                        .into_owned();
                let mut args = Vec::new();
                let mut cur = n.a;
                while !cur.is_null() {
                    args.push(eval((*cur).a, env));
                    cur = (*cur).next;
                }
                match name.as_str() {
                    "f" => Value::Int(args[0].as_int() * 2), // 示例内建函数 f(n)=n*2
                    "add" => Value::Int(args[0].as_int() + args[1].as_int()),
                    _ => panic!("unknown function {name}"),
                }
            }
            _ => panic!("unknown tag {}", n.tag),
        }
    }
}

impl Value {
    fn as_int(&self) -> i64 {
        match self {
            Value::Int(v) => *v,
            Value::Float(v) => *v as i64,
            _ => panic!("not int"),
        }
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Nil => false,
        _ => true,
    }
}

/// 算术二元：Int/Int → Int；混合或 Float → Float（提升，与 expr 语义一致）；+ 支持字符串拼接。
fn arith_bin(op: i32, l: &Value, r: &Value) -> Value {
    if op == OP_ADD {
        if let (Value::Str(a), Value::Str(b)) = (l, r) {
            return Value::Str(format!("{a}{b}"));
        }
    }
    let li = match l {
        Value::Int(v) => *v as f64,
        Value::Float(v) => *v,
        _ => panic!("type error"),
    };
    let ri = match r {
        Value::Int(v) => *v as f64,
        Value::Float(v) => *v,
        _ => panic!("type error"),
    };
    let fi = match op {
        OP_ADD => li + ri,
        OP_SUB => li - ri,
        OP_MUL => li * ri,
        OP_DIV => li / ri,
        _ => panic!("unknown arith op"),
    };
    if matches!(l, Value::Int(_)) && matches!(r, Value::Int(_)) {
        Value::Int(fi as i64)
    } else {
        Value::Float(fi)
    }
}
fn cmp_lt(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x < y,
        (Value::Float(x), Value::Float(y)) => x < y,
        (Value::Str(x), Value::Str(y)) => x < y,
        _ => panic!("type error"),
    }
}

// ================= 主流程 =================

fn main() {
    let cases: &[(&str, &[(&str, Value)])] = &[
        ("1 + 2 * 3", &[]),
        ("(1 + 2) * 3", &[]),
        ("10 / 4", &[]),
        ("10 % 3", &[]),
        ("-5 + 3", &[]),
        ("1.5 * 2", &[]),
        ("\"hello\" + \" world\"", &[]),
        ("\"a\" == \"a\"", &[]),
        ("3 < 5 && 2 >= 2", &[]),
        ("!true", &[]),
        ("true ? \"yes\" : \"no\"", &[]),
        ("x * 2 + 1", &[("x", Value::Int(10))]),
        ("f(3) + 1", &[]),
        ("add(2, 5) * 3", &[]),
    ];

    // 构建 Island + 求值（每个表达式一个 Nest：区域化 + 整体销毁）
    for (expr, env_src) in cases {
        let mut nest = Nest::new("expr");
        let mut env = HashMap::new();
        for (k, v) in *env_src {
            env.insert(k.to_string(), v.clone());
        }

        let handle = nest_scope!(nest, |scope| {
            let mut parser = Parser::new(expr, &nest, scope);
            let root = parser.parse_expr();
            // 裸指针 → Handle（校验 + pin）；root 对象图经保守扫描保活
            nest.export_raw::<Node>(root as usize).expect("root alive")
        });

        // 外部驱动求值（经 Handle 进入，递归遍历裸指针字段）
        let result = nest
            .with(&handle, |gc| {
                let root = unsafe { gc.as_ptr() };
                eval(root, &env)
            })
            .expect("handle valid");

        println!("{expr} = {}", result.fmt());
        nest.destroy();
    }
    println!(
        "GOOSE expr-eval: {} expressions evaluated (AST in GC Islands)",
        cases.len()
    );
}
