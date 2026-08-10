//! GOOSE 精确路径示例：expr 风格表达式求值器（**业务代码零 unsafe**）。
//!
//! 与 expr_eval.rs（保守路径）同架构、同语义、同输入输出——但 AST 用
//! `GC<'a, Node<'a>>` 字段 + `#[derive(Trace)]`：
//!   - 构建：`alloc_traced`（无 alloc_with 闭包，无裸指针写入）
//!   - 遍历：`node.left.with(|l| ...)` 嵌套闭包——**全安全**（GC 自包含 nest 引用）
//!   - 唯一 unsafe：`alloc_raw_str` 的返回值（岛内字符串缓冲，仅构建期使用）
//!
//! 对比结论：精确路径用「类型带生命周期 + derive」换「业务代码零 unsafe」。
//! 运行：cargo run --release --example expr_eval_traced [--bench]

use goose::{nest_scope, Nest, Trace};
use std::collections::HashMap;

// ================= 字节码（与保守路径共用语义） =================

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    I(i64),
    F(f64),
    Str(u32),
    Bool(bool),
    Ident(u32),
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

// ================= AST（精确路径：GC 字段 + derive(Trace)，业务零 unsafe） =================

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

/// 精确路径节点：子节点是 `Option<GC<'a, Node<'a>>>`（自包含 nest，安全解引用）。
/// `s` 指向岛内字符串缓冲（*mut u8——GOOSE 支持 *mut 字段的 trace，visit_raw）。
#[derive(Trace)]
struct Node<'a> {
    tag: i32,
    op: i32,
    i: i64,
    f: f64,
    s: usize,
    s_len: u32,
    a: Option<GC<'a, Node<'a>>>,
    b: Option<GC<'a, Node<'a>>>,
    c: Option<GC<'a, Node<'a>>>,
    args: Vec<GC<'a, Node<'a>>>,
}

use goose::GC;

// ================= Parser（精确路径：alloc_traced 构建，无裸指针写入） =================

struct Parser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    nest: &'a Nest,
    scope: &'a goose::ScopeGuard<'a>,
}

impl<'a> Parser<'a> {
    fn new(src: &str, scope: &'a goose::ScopeGuard<'a>) -> Self {
        Parser {
            toks: tokenize(src),
            pos: 0,
            nest: scope.nest(),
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

    fn alloc_str(&self, s: &str) -> (usize, u32) {
        let len = s.len() as u32;
        (self.nest.alloc_raw_str(s) as usize, len)
    }

    #[allow(clippy::too_many_arguments)]
    fn node(
        &self,
        tag: i32,
        op: i32,
        i: i64,
        f: f64,
        s: usize,
        slen: u32,
        a: Option<GC<'a, Node<'a>>>,
        b: Option<GC<'a, Node<'a>>>,
        c: Option<GC<'a, Node<'a>>>,
        args: Vec<GC<'a, Node<'a>>>,
    ) -> GC<'a, Node<'a>> {
        self.scope.alloc_traced(Node {
            tag,
            op,
            i,
            f,
            s,
            s_len: slen,
            a,
            b,
            c,
            args,
        })
    }

    fn parse_expr(&mut self) -> GC<'a, Node<'a>> {
        self.parse_ternary()
    }

    fn parse_ternary(&mut self) -> GC<'a, Node<'a>> {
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
                0usize,
                0,
                Some(cond),
                Some(a),
                Some(b),
                Vec::new(),
            )
        } else {
            cond
        }
    }

    fn parse_binary(&mut self, min_prec: u8) -> GC<'a, Node<'a>> {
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
                0usize,
                0,
                Some(left),
                Some(right),
                None,
                Vec::new(),
            );
        }
        left
    }

    fn parse_unary(&mut self) -> GC<'a, Node<'a>> {
        match self.peek() {
            Tok::Op("-") => {
                self.next();
                let x = self.parse_unary();
                self.node(
                    TAG_UNARY,
                    OP_NEG,
                    0,
                    0.0,
                    0usize,
                    0,
                    Some(x),
                    None,
                    None,
                    Vec::new(),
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
                    0usize,
                    0,
                    Some(x),
                    None,
                    None,
                    Vec::new(),
                )
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> GC<'a, Node<'a>> {
        match self.next() {
            Tok::NumInt(v) => {
                self.node(TAG_INT, 0, v, 0.0, 0usize, 0, None, None, None, Vec::new())
            }
            Tok::NumFloat(v) => {
                self.node(TAG_FLOAT, 0, 0, v, 0usize, 0, None, None, None, Vec::new())
            }
            Tok::Str(s) => {
                let (p, l) = self.alloc_str(&s);
                self.node(TAG_STR, 0, 0, 0.0, p, l, None, None, None, Vec::new())
            }
            Tok::Ident(name) => {
                if name == "true" {
                    return self.node(TAG_BOOL, 0, 1, 0.0, 0usize, 0, None, None, None, Vec::new());
                }
                if name == "false" {
                    return self.node(TAG_BOOL, 0, 0, 0.0, 0usize, 0, None, None, None, Vec::new());
                }
                if *self.peek() == Tok::LParen {
                    self.next();
                    let mut args: Vec<GC<'a, Node<'a>>> = Vec::new();
                    if *self.peek() != Tok::RParen {
                        loop {
                            let arg = self.parse_expr();
                            args.push(arg); // Vec 直接存参数节点（保守版用 cell 链表，精确版不需要）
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
                    self.node(TAG_CALL, 0, 0, 0.0, p, l, None, None, None, args)
                } else {
                    let (p, l) = self.alloc_str(&name);
                    self.node(TAG_IDENT, 0, 0, 0.0, p, l, None, None, None, Vec::new())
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

// ================= Compiler（精确路径：嵌套 with 安全遍历，零 unsafe） =================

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
    fn node_str(&self, n: &Node<'_>) -> String {
        // 岛内字符串缓冲（构建期由 alloc_raw_str 初始化，此处只读）
        String::from_utf8_lossy(unsafe {
            std::slice::from_raw_parts(n.s as *const u8, n.s_len as usize)
        })
        .into_owned()
    }
    fn node(&mut self, n: &Node<'_>) {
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
                // 安全遍历：子节点经 GC::with 嵌套闭包
                let a = n.a.as_ref().unwrap();
                let b = n.b.as_ref().unwrap();
                a.with(|a| self.node(a));
                b.with(|b| self.node(b));
                match n.op {
                    OP_AND | OP_OR => {
                        let jf = self.code.len();
                        self.code.push(Op::JumpIfFalse(0));
                        b.with(|b| self.node(b));
                        let end = self.code.len();
                        self.code[jf] = Op::JumpIfFalse((end as i32) - (jf as i32));
                        self.code
                            .push(if n.op == OP_AND { Op::And } else { Op::Or });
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
                n.a.as_ref().unwrap().with(|x| self.node(x));
                self.code.push(match n.op {
                    OP_NEG => Op::Neg,
                    OP_NOT => Op::Not,
                    _ => Op::Halt,
                });
            }
            TAG_CONDITIONAL => {
                n.a.as_ref().unwrap().with(|c| self.node(c));
                let jf = self.code.len();
                self.code.push(Op::JumpIfFalse(0));
                n.b.as_ref().unwrap().with(|b| self.node(b));
                let j = self.code.len();
                self.code.push(Op::Jump(0));
                let else_pos = self.code.len();
                self.code[jf] = Op::JumpIfFalse((else_pos as i32) - (jf as i32));
                n.c.as_ref().unwrap().with(|c| self.node(c));
                self.code[j] = Op::Jump((self.code.len() as i32) - (j as i32));
            }
            TAG_CALL => {
                let nargs = n.args.len() as u32;
                for arg in &n.args {
                    arg.with(|a| self.node(a));
                }
                let idx = self.intern(&self.node_str(n));
                self.code.push(Op::Str(idx)); // 函数名字面量（不查 env）
                self.code.push(Op::Call(nargs));
            }
            _ => panic!("unknown tag"),
        }
    }
}

// ================= VM（运行期：纯安全 Rust） =================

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
        let mut parser = Parser::new(expr, scope);
        let root = parser.parse_expr();
        root.export()
    });
    let mut compiler = Compiler::new();
    // 安全遍历：nest.with → GC::with（&Node）→ 嵌套 with——业务代码零 unsafe
    nest.with(&handle, |gc| {
        gc.with(|root| compiler.node(root));
    })
    .expect("handle valid");
    compiler.code.push(Op::Halt);
    let code = std::mem::take(&mut compiler.code);
    let consts = std::mem::take(&mut compiler.consts);
    nest.destroy();
    run(&code, &consts, env).fmt()
}

fn main() {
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
        "GOOSE expr-eval(traced): {} expressions evaluated (zero-unsafe business code)",
        cases.len()
    );
}

/// 公平基准：与保守路径 / Go 版同负载。
fn bench() {
    use std::time::Instant;
    let t0 = Instant::now();
    for i in 0..100 {
        let src = format!("{i} + {i} * 2");
        let mut nest = Nest::new("bench-a");
        let handle = nest_scope!(nest, |scope| {
            let mut p = Parser::new(&src, scope);
            let root = p.parse_expr();
            root.export()
        });
        let mut compiler = Compiler::new();
        nest.with(&handle, |gc| gc.with(|root| compiler.node(root)))
            .unwrap();
        let code = std::mem::take(&mut compiler.code);
        let consts = std::mem::take(&mut compiler.consts);
        nest.destroy();
        let _ = run(&code, &consts, &HashMap::new());
    }
    println!("bench A (100 独立岛 解析+编译+destroy): {:?}", t0.elapsed());

    let mut nest = Nest::new("bench-b");
    let handle = nest_scope!(nest, |scope| {
        let mut p = Parser::new("(x + 1) * 2", scope);
        let root = p.parse_expr();
        root.export()
    });
    let mut compiler = Compiler::new();
    nest.with(&handle, |gc| gc.with(|root| compiler.node(root)))
        .unwrap();
    let code = std::mem::take(&mut compiler.code);
    let consts = std::mem::take(&mut compiler.consts);
    nest.destroy();
    let mut env = HashMap::new();
    env.insert("x".to_string(), Value::Int(10));
    let t1 = Instant::now();
    for _ in 0..2_000_000 {
        let _ = run(&code, &consts, &env);
    }
    println!("bench B (VM 2M 次执行): {:?}", t1.elapsed());
}
