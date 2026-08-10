//! Lexer：按 Django 分隔符切段——{{ 变量 }} / {% 标签 %} / {# 注释 #} / 文本。

#[derive(Clone, Debug, PartialEq)]
pub enum Seg {
    Text(String),
    Var(String), // {{ ... }} 内部源码（trim 后）
    Tag(String), // {% ... %} 内部源码（trim 后）
    Comment(String),
}

pub fn lex(tpl: &str) -> Vec<Seg> {
    let b = tpl.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut text = String::new();
    while i < b.len() {
        if b[i] == b'{' && i + 1 < b.len() && b[i + 1] == b'{' {
            if !text.is_empty() {
                out.push(Seg::Text(std::mem::take(&mut text)));
            }
            i += 2;
            let start = i;
            while i + 1 < b.len() && !(b[i] == b'}' && b[i + 1] == b'}') {
                i += 1;
            }
            out.push(Seg::Var(tpl[start..i].trim().to_string()));
            i += 2;
        } else if b[i] == b'{' && i + 1 < b.len() && b[i + 1] == b'%' {
            if !text.is_empty() {
                out.push(Seg::Text(std::mem::take(&mut text)));
            }
            i += 2;
            let start = i;
            while i + 1 < b.len() && !(b[i] == b'%' && b[i + 1] == b'}') {
                i += 1;
            }
            out.push(Seg::Tag(tpl[start..i].trim().to_string()));
            i += 2;
        } else if b[i] == b'{' && i + 1 < b.len() && b[i + 1] == b'#' {
            if !text.is_empty() {
                out.push(Seg::Text(std::mem::take(&mut text)));
            }
            i += 2;
            let start = i;
            while i + 1 < b.len() && !(b[i] == b'#' && b[i + 1] == b'}') {
                i += 1;
            }
            out.push(Seg::Comment(tpl[start..i].to_string()));
            i += 2;
        } else {
            text.push(b[i] as char);
            i += 1;
        }
    }
    if !text.is_empty() {
        out.push(Seg::Text(text));
    }
    out
}
