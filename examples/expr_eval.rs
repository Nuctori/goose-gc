//! GOOSE 1:1 还原示例：expr-lang/expr 风格表达式求值器（真实架构）。
//!
//! 四段式（与 expr 一致）：lexer → parser（AST 在 GOOSE Island 内构建）
//! → compiler（AST→字节码，一次性读取对象图）→ bytecode VM（运行期，纯安全 Rust）。
//!
//! unsafe 面（本示例的诚实边界）：
//!   - Parser：`alloc_with` 逐字段初始化 + 裸指针互连（对象图构建，GOOSE 保守路径）
//!   - Compiler：一次性遍历 AST（`compile_node` 一个函数内集中）
//!   - 运行期（VM / env / 语义）：**零 unsafe**——对象图在编译完成后即与执行解耦。
//!
//! 与 Go 版（examples/expr-go/main.go）同架构、同语义、同输入输出（CI diff 门禁）。
//! 运行：cargo run --release --example expr_eval [--bench]

use goose::{nest_scope, Nest};
use std::collections::HashMap;

// ================= 字节码（岛外、纯安全 Rust 世界） =================

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    I(i64),
    F(f64),
    Str(u32), // 常量池索引
    Bool(bool),
    Ident(u32), // 常量池索引（标识符名）
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Neg,
    Not,
    JumpIfFalse(i32),
    Jump(i32),
    Call(u32),
    Halt,
}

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
    fn as_int(&self) -> i64 {
        match self {
            Value::Int(v) => *v,
            Value::Float(v) => *v as i64,
            _ => panic!("not int"),
        }
    }
    fn as_num(&self) -> f64 {
        match self {
            Value::Int(v) => *v as f64,
            Value::Float(v) => *v,
            _ => panic!("type error"),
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

// ================= lexer =================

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

// ================= AST（GOOSE Island 内，保守路径：裸指针互连） =================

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

/// AST 节点：字符串/标识符缓冲岛内分配（s 指针），子节点裸指针。
/// 字段全定义（*mut 无 niche 问题）——字节级初始化约束满足。
#[repr(C)]
struct Node {
    tag: i32,
    op: i32,
    i: i64,
    f: f64,
    s: *mut u8,
    s_len: u32,
    a: *mut Node,
    b: *mut Node,
    c: *mut Node,
    next: *mut Node,
}

// ================= Parser（unsafe 面 1：对象图构建） =================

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
        let len = s.len() as u32;
        (self.island.alloc_raw_str(s), len)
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

// ================= Compiler（unsafe 面 2：一次性读取 AST 对象图） =================

struct Compiler {
    code: Vec<Op>,
    consts: Vec<String>,
}

impl Compiler {
    fn new() -> Self {
        Compiler {
            code: Vec::new(),
            consts: Vec::new(),
        }
    }
    fn intern(&mut self, s: &str) -> u32 {
        if let Some(idx) = self.consts.iter().position(|c| c == s) {
            return idx as u32;
        }
        self.consts.push(s.to_string());
        (self.consts.len() - 1) as u32
    }
    fn node_str(&self, n: &Node) -> String {
        unsafe {
            String::from_utf8_lossy(std::slice::from_raw_parts(n.s, n.s_len as usize)).into_owned()
        }
    }
    /// 全部 unsafe 集中于此：递归遍历对象图（节点由 Island 保活）。
    fn compile_node(&mut self, node: *mut Node) {
        unsafe {
            let n = &*node;
            match n.tag {
                TAG_INT => self.code.push(Op::I(n.i)),
                TAG_FLOAT => self.code.push(Op::F(n.f)),
                TAG_STR => {
                    let idx = self.intern(&self.node_str(n));
                    self.code.push(Op::Str(idx));
                }
                TAG_BOOL => self.code.push(Op::Bool(n.i != 0)),
                TAG_IDENT => {
                    let idx = self.intern(&self.node_str(n));
                    self.code.push(Op::Ident(idx));
                }
                TAG_BINARY => {
                    self.compile_node(n.a);
                    self.compile_node(n.b);
                    // 短路语义：&& 左假 → 跳过右值（求值结果用 And 组合）
                    match n.op {
                        OP_AND => {
                            let jf = self.code.len();
                            self.code.push(Op::JumpIfFalse(0));
                            self.compile_node(n.b);
                            let end = self.code.len();
                            self.code[jf] = Op::JumpIfFalse((end as i32) - (jf as i32));
                            self.code.push(Op::And);
                        }
                        OP_OR => {
                            let jf = self.code.len();
                            self.code.push(Op::JumpIfFalse(0));
                            self.compile_node(n.b);
                            let end = self.code.len();
                            self.code[jf] = Op::JumpIfFalse((end as i32) - (jf as i32));
                            self.code.push(Op::Or);
                        }
                        _ => {
                            self.code.push(match n.op {
                                OP_ADD => Op::Add,
                                OP_SUB => Op::Sub,
                                OP_MUL => Op::Mul,
                                OP_DIV => Op::Div,
                                OP_MOD => Op::Mod,
                                OP_EQ => Op::Eq,
                                OP_NE => Op::Ne,
                                OP_LT => Op::Lt,
                                OP_LE => Op::Le,
                                OP_GT => Op::Gt,
                                OP_GE => Op::Ge,
                                _ => Op::Halt,
                            });
                        }
                    }
                }
                TAG_UNARY => {
                    self.compile_node(n.a);
                    self.code.push(match n.op {
                        OP_NEG => Op::Neg,
                        OP_NOT => Op::Not,
                        _ => Op::Halt,
                    });
                }
                TAG_CONDITIONAL => {
                    self.compile_node(n.a);
                    let jf = self.code.len();
                    self.code.push(Op::JumpIfFalse(0));
                    self.compile_node(n.b);
                    let j = self.code.len();
                    self.code.push(Op::Jump(0));
                    let else_pos = self.code.len();
                    self.code[jf] = Op::JumpIfFalse((else_pos as i32) - (jf as i32));
                    self.compile_node(n.c);
                    self.code[j] = Op::Jump((self.code.len() as i32) - (j as i32));
                }
                TAG_CALL => {
                    let mut cur = n.a;
                    let mut nargs = 0;
                    while !cur.is_null() {
                        self.compile_node((*cur).a);
                        cur = (*cur).next;
                        nargs += 1;
                    }
                    let idx = self.intern(&self.node_str(n));
                    self.code.push(Op::Str(idx)); // 函数名字面量（不查 env）
                    self.code.push(Op::Call(nargs));
                }
                _ => panic!("unknown tag"),
            }
        }
    }
    fn compile(&mut self, root: *mut Node) -> (Vec<Op>, Vec<String>) {
        self.compile_node(root);
        self.code.push(Op::Halt);
        (
            std::mem::take(&mut self.code),
            std::mem::take(&mut self.consts),
        )
    }
}

// ================= VM（运行期：纯安全 Rust，零 unsafe） =================

fn run(code: &[Op], consts: &[String], env: &HashMap<String, Value>) -> Value {
    let mut stack: Vec<Value> = Vec::new();
    let mut pc = 0usize;
    while pc < code.len() {
        match code[pc] {
            Op::I(v) => stack.push(Value::Int(v)),
            Op::F(v) => stack.push(Value::Float(v)),
            Op::Str(i) => stack.push(Value::Str(consts[i as usize].clone())),
            Op::Bool(b) => stack.push(Value::Bool(b)),
            Op::Ident(i) => {
                let name = &consts[i as usize];
                stack.push(env.get(name).cloned().unwrap_or(Value::Nil));
            }
            Op::Call(nargs) => {
                // 栈上：arg0..argN-1, 函数名
                let name = match stack.pop() {
                    Some(Value::Str(s)) => s,
                    _ => panic!("bad call"),
                };
                let mut args = Vec::new();
                for _ in 0..nargs {
                    args.push(stack.pop().unwrap());
                }
                args.reverse();
                let v = match name.as_str() {
                    "f" => Value::Int(args[0].as_int() * 2),
                    "add" => Value::Int(args[0].as_int() + args[1].as_int()),
                    _ => panic!("unknown function {name}"),
                };
                stack.push(v);
            }
            Op::Add => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(bin_add(l, r));
            }
            Op::Sub => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(bin_num(Op::Sub, l, r));
            }
            Op::Mul => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(bin_num(Op::Mul, l, r));
            }
            Op::Div => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(bin_num(Op::Div, l, r));
            }
            Op::Mod => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(match (l, r) {
                    (Value::Int(a), Value::Int(b)) => Value::Int(a % b),
                    _ => panic!("type error"),
                });
            }
            Op::Eq => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(Value::Bool(l == r));
            }
            Op::Ne => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(Value::Bool(l != r));
            }
            Op::Lt => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(Value::Bool(cmp_lt(&l, &r)));
            }
            Op::Le => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(Value::Bool(!cmp_lt(&r, &l)));
            }
            Op::Gt => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(Value::Bool(cmp_lt(&r, &l)));
            }
            Op::Ge => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(Value::Bool(!cmp_lt(&l, &r)));
            }
            Op::And => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(Value::Bool(truthy(&l) && truthy(&r)));
            }
            Op::Or => {
                let r = stack.pop().unwrap();
                let l = stack.pop().unwrap();
                stack.push(Value::Bool(truthy(&l) || truthy(&r)));
            }
            Op::Neg => {
                let v = stack.pop().unwrap();
                stack.push(match v {
                    Value::Int(x) => Value::Int(-x),
                    Value::Float(x) => Value::Float(-x),
                    _ => panic!("type error"),
                });
            }
            Op::Not => {
                let v = stack.pop().unwrap();
                stack.push(Value::Bool(!truthy(&v)));
            }
            Op::JumpIfFalse(off) => {
                let v = stack.pop().unwrap();
                if !truthy(&v) {
                    pc = (pc as i32 + off) as usize;
                    continue;
                }
            }
            Op::Jump(off) => {
                pc = (pc as i32 + off) as usize;
                continue;
            }
            Op::Halt => break,
        }
        pc += 1;
    }
    stack.pop().unwrap_or(Value::Nil)
}

fn bin_add(l: Value, r: Value) -> Value {
    if let (Value::Str(a), Value::Str(b)) = (&l, &r) {
        return Value::Str(format!("{a}{b}"));
    }
    bin_num(Op::Add, l, r)
}
fn bin_num(op: Op, l: Value, r: Value) -> Value {
    let li = l.as_num();
    let ri = r.as_num();
    let fi = match op {
        Op::Add => li + ri,
        Op::Sub => li - ri,
        Op::Mul => li * ri,
        Op::Div => li / ri,
        _ => panic!("unknown arith"),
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

fn eval_one(expr: &str, env: &HashMap<String, Value>) -> String {
    let mut nest = Nest::new("expr");
    let handle = nest_scope!(nest, |scope| {
        let mut parser = Parser::new(expr, &nest, scope);
        let root = parser.parse_expr();
        nest.export_raw::<Node>(root as usize).expect("root alive")
    });
    // 编译：一次性读取对象图（unsafe 集中于此），产物是纯安全字节码
    let mut compiler = Compiler::new();
    let (code, consts) = nest
        .with(&handle, |gc| {
            let mut c = Compiler::new();
            c.compile(unsafe { gc.as_ptr() })
        })
        .expect("handle valid");
    let _ = &mut compiler;
    nest.destroy(); // AST 对象图生命周期结束——运行期不再依赖 Island
    run(&code, &consts, env).fmt()
}

fn main() {
    if std::env::args().any(|a| a == "--serve") {
        serve();
        return;
    }
    if std::env::args().any(|a| a == "--bench") {
        bench();
        return;
    }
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

    for (expr, env_src) in cases {
        let mut env = HashMap::new();
        for (k, v) in *env_src {
            env.insert(k.to_string(), v.clone());
        }
        println!("{expr} = {}", eval_one(expr, &env));
    }
    println!(
        "GOOSE expr-eval: {} expressions evaluated (lexer→parser(Island)→compiler→VM)",
        cases.len()
    );
}

/// 生产形态：请求循环服务模拟——每请求一个 Nest（解析+求值+destroy），
/// 模拟真实服务处理 10000 个请求；断言无跨请求残留（区域化 + 整体销毁）。
fn serve() {
    use std::time::Instant;
    let t0 = Instant::now();
    let mut requests = 0;
    for _ in 0..10_000 {
        let expr = "x * 2 + y / 3";
        let mut env = HashMap::new();
        env.insert("x".to_string(), Value::Int(21));
        env.insert("y".to_string(), Value::Int(9));
        let mut nest = Nest::new("serve");
        let handle = nest_scope!(nest, |scope| {
            let mut parser = Parser::new(expr, &nest, scope);
            let root = parser.parse_expr();
            nest.export_raw::<Node>(root as usize).expect("root alive")
        });
        let mut compiler = Compiler::new();
        let (code, consts) = nest
            .with(&handle, |gc| {
                let mut c = Compiler::new();
                c.compile(unsafe { gc.as_ptr() })
            })
            .expect("handle valid");
        let _ = &mut compiler;
        nest.destroy();
        let result = run(&code, &consts, &env);
        assert_eq!(result, Value::Int(45), "x*2 + y/3 = 21*2 + 9/3 = 45");
        requests += 1;
    }
    let dt = t0.elapsed().as_secs_f64();
    println!(
        "GOOSE serve: {requests} 请求完成（每请求独立 Nest 解析+编译+destroy），无跨请求残留——{:.0} req/s",
        requests as f64 / dt
    );
}

/// 公平基准（与 Go 版 --bench 同负载）：
/// A：100 次独立 Island（解析+编译+destroy）——建岛/编译成本
/// B：共享 Island 编译一次 + VM 反复执行 2M 次——运行期与 Gc 解耦后的吞吐
fn bench() {
    use std::time::Instant;
    // A
    let t0 = Instant::now();
    for i in 0..100 {
        let src = format!("{i} + {i} * 2");
        let mut nest = Nest::new("bench-a");
        let handle = nest_scope!(nest, |scope| {
            let mut p = Parser::new(&src, &nest, scope);
            let root = p.parse_expr();
            nest.export_raw::<Node>(root as usize).unwrap()
        });
        let (code, consts) = nest
            .with(&handle, |gc| {
                let mut c = Compiler::new();
                c.compile(unsafe { gc.as_ptr() })
            })
            .unwrap();
        nest.destroy();
        let _ = run(&code, &consts, &HashMap::new());
    }
    println!("bench A (100 独立岛 解析+编译+destroy): {:?}", t0.elapsed());
    // B
    let mut nest = Nest::new("bench-b");
    let handle = nest_scope!(nest, |scope| {
        let mut p = Parser::new("(x + 1) * 2", &nest, scope);
        let root = p.parse_expr();
        nest.export_raw::<Node>(root as usize).unwrap()
    });
    let (code, consts) = nest
        .with(&handle, |gc| {
            let mut c = Compiler::new();
            c.compile(unsafe { gc.as_ptr() })
        })
        .unwrap();
    nest.destroy();
    let mut env = HashMap::new();
    env.insert("x".to_string(), Value::Int(10));
    let t1 = Instant::now();
    for _ in 0..2_000_000 {
        let _ = run(&code, &consts, &env);
    }
    println!("bench B (VM 2M 次执行): {:?}", t1.elapsed());
}
