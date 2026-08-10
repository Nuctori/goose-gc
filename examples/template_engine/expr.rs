//! 表达式解析器（精确路径）：Pratt + 过滤器链 + 列表字面量。
//! 节点为 `GC<'a, Node<'a>>`（alloc_traced 构建）——后续渲染经 `with` 安全遍历。

use crate::ast::*;
use goose::{Nest, GC};

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Int(i64),
    Float(f64),
    Str(String),
    Ident(String),
    Op(&'static str),
    LParen,
    RParen,
    Comma,
    LBracket,
    RBracket,
    Dot,
    Pipe,
    Colon,
    End,
}

fn tok_expr(src: &str) -> Vec<Tok> {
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
                let t = &src[start..i];
                if t.contains('.') {
                    out.push(Tok::Float(t.parse().unwrap()));
                } else {
                    out.push(Tok::Int(t.parse().unwrap()));
                }
            }
            b'"' | b'\'' => {
                let q = c;
                i += 1;
                let start = i;
                while i < b.len() && b[i] != q {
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
                let name = &src[start..i];
                match name {
                    "and" => out.push(Tok::Op("&&")),
                    "or" => out.push(Tok::Op("||")),
                    "not" => out.push(Tok::Op("!")),
                    _ => out.push(Tok::Ident(name.to_string())),
                }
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
            b'[' => {
                out.push(Tok::LBracket);
                i += 1;
            }
            b']' => {
                out.push(Tok::RBracket);
                i += 1;
            }
            b'.' => {
                out.push(Tok::Dot);
                i += 1;
            }
            b'|' => {
                out.push(Tok::Pipe);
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

/// 表达式解析器。`nest/scope` 提供 Island 分配（alloc_traced）。
pub struct ExprParser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    nest: &'a Nest,
    scope: &'a goose::ScopeGuard<'a>,
}

impl<'a> ExprParser<'a> {
    pub fn new(src: &str, nest: &'a Nest, scope: &'a goose::ScopeGuard<'a>) -> Self {
        ExprParser {
            toks: tok_expr(src),
            pos: 0,
            nest,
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

    pub fn alloc_str(&self, s: &str) -> (usize, u32) {
        let len = s.len() as u32;
        (self.nest.alloc_raw_str(s) as usize, len)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn node(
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
        children: Vec<GC<'a, Node<'a>>>,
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
            children,
        })
    }

    /// 表达式 → 根节点（GC）。消费全部 token。
    pub fn parse(&mut self) -> GC<'a, Node<'a>> {
        let mut e = self.parse_or();
        // 过滤器链（最低优先级）
        while *self.peek() == Tok::Pipe {
            self.next();
            let name = match self.next() {
                Tok::Ident(n) => n,
                _ => panic!("bad filter name"),
            };
            let (p, l) = self.alloc_str(&name);
            let arg = if *self.peek() == Tok::Colon {
                self.next();
                let a = self.parse_or();
                Some(a)
            } else {
                None
            };
            e = self.node(E_FILTER, 0, 0, 0.0, p, l, Some(e), arg, None, Vec::new());
        }
        assert!(*self.peek() == Tok::End, "表达式未完整消费");
        e
    }

    fn parse_or(&mut self) -> GC<'a, Node<'a>> {
        let mut l = self.parse_and();
        while *self.peek() == Tok::Op("||") {
            self.next();
            let r = self.parse_and();
            l = self.node(
                E_BIN,
                OP_OR,
                0,
                0.0,
                0,
                0,
                Some(l),
                Some(r),
                None,
                Vec::new(),
            );
        }
        l
    }
    fn parse_and(&mut self) -> GC<'a, Node<'a>> {
        let mut l = self.parse_cmp();
        while *self.peek() == Tok::Op("&&") {
            self.next();
            let r = self.parse_cmp();
            l = self.node(
                E_BIN,
                OP_AND,
                0,
                0.0,
                0,
                0,
                Some(l),
                Some(r),
                None,
                Vec::new(),
            );
        }
        l
    }
    fn parse_cmp(&mut self) -> GC<'a, Node<'a>> {
        let mut l = self.parse_add();
        loop {
            let op = match self.peek() {
                Tok::Op("==") => OP_EQ,
                Tok::Op("!=") => OP_NE,
                Tok::Op("<") => OP_LT,
                Tok::Op("<=") => OP_LE,
                Tok::Op(">") => OP_GT,
                Tok::Op(">=") => OP_GE,
                _ => break,
            };
            self.next();
            let r = self.parse_add();
            l = self.node(E_BIN, op, 0, 0.0, 0, 0, Some(l), Some(r), None, Vec::new());
        }
        l
    }
    fn parse_add(&mut self) -> GC<'a, Node<'a>> {
        let mut l = self.parse_mul();
        loop {
            let op = match self.peek() {
                Tok::Op("+") => OP_ADD,
                Tok::Op("-") => OP_SUB,
                _ => break,
            };
            self.next();
            let r = self.parse_mul();
            l = self.node(E_BIN, op, 0, 0.0, 0, 0, Some(l), Some(r), None, Vec::new());
        }
        l
    }
    fn parse_mul(&mut self) -> GC<'a, Node<'a>> {
        let mut l = self.parse_unary();
        loop {
            let op = match self.peek() {
                Tok::Op("*") => OP_MUL,
                Tok::Op("/") => OP_DIV,
                Tok::Op("%") => OP_MOD,
                _ => break,
            };
            self.next();
            let r = self.parse_unary();
            l = self.node(E_BIN, op, 0, 0.0, 0, 0, Some(l), Some(r), None, Vec::new());
        }
        l
    }
    fn parse_unary(&mut self) -> GC<'a, Node<'a>> {
        match self.peek() {
            Tok::Op("-") => {
                self.next();
                let x = self.parse_unary();
                self.node(
                    E_UNARY,
                    OP_NEG,
                    0,
                    0.0,
                    0,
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
                    E_UNARY,
                    OP_NOT,
                    0,
                    0.0,
                    0,
                    0,
                    Some(x),
                    None,
                    None,
                    Vec::new(),
                )
            }
            _ => self.parse_postfix(),
        }
    }
    fn parse_postfix(&mut self) -> GC<'a, Node<'a>> {
        let mut e = self.parse_primary();
        loop {
            match self.peek() {
                Tok::Dot => {
                    self.next();
                    let name = match self.next() {
                        Tok::Ident(n) => n,
                        _ => panic!("bad attr"),
                    };
                    let (p, l) = self.alloc_str(&name);
                    e = self.node(E_ATTR, 0, 0, 0.0, p, l, Some(e), None, None, Vec::new());
                }
                Tok::LBracket => {
                    self.next();
                    let idx = self.parse_or();
                    assert!(*self.peek() == Tok::RBracket);
                    self.next();
                    e = self.node(
                        E_INDEX,
                        0,
                        0,
                        0.0,
                        0,
                        0,
                        Some(e),
                        Some(idx),
                        None,
                        Vec::new(),
                    );
                }
                _ => break,
            }
        }
        e
    }
    fn parse_primary(&mut self) -> GC<'a, Node<'a>> {
        match self.next() {
            Tok::Int(v) => self.node(E_INT, 0, v, 0.0, 0, 0, None, None, None, Vec::new()),
            Tok::Float(v) => self.node(E_FLOAT, 0, 0, v, 0, 0, None, None, None, Vec::new()),
            Tok::Str(s) => {
                let (p, l) = self.alloc_str(&s);
                self.node(E_STR, 0, 0, 0.0, p, l, None, None, None, Vec::new())
            }
            Tok::Ident(name) => match name.as_str() {
                "true" => self.node(E_BOOL, 0, 1, 0.0, 0, 0, None, None, None, Vec::new()),
                "false" => self.node(E_BOOL, 0, 0, 0.0, 0, 0, None, None, None, Vec::new()),
                _ => {
                    let (p, l) = self.alloc_str(&name);
                    self.node(E_IDENT, 0, 0, 0.0, p, l, None, None, None, Vec::new())
                }
            },
            Tok::LParen => {
                let e = self.parse_or();
                assert!(*self.peek() == Tok::RParen);
                self.next();
                e
            }
            Tok::LBracket => {
                let mut elems: Vec<GC<'a, Node<'a>>> = Vec::new();
                if *self.peek() != Tok::RBracket {
                    loop {
                        let e = self.parse_or();
                        elems.push(e);
                        if *self.peek() == Tok::Comma {
                            self.next();
                        } else {
                            break;
                        }
                    }
                }
                assert!(*self.peek() == Tok::RBracket);
                self.next();
                self.node(E_LIST, 0, 0, 0.0, 0, 0, None, None, None, elems)
            }
            t => panic!("unexpected token {t:?}"),
        }
    }
}
