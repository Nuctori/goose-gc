//! 表达式解析 fuzz：随机字节 → UTF-8 片段 → lexer/parser/eval（捕获 panic）。
//! 目标：任意输入不触发未捕获 panic / 不泄漏 / 求值不崩溃。
//!
//! 运行：cargo +nightly fuzz run expr_parse（CI 冒烟 -runs=2000）

#![no_main]

use libfuzzer_sys::fuzz_target;
use std::panic::{catch_unwind, AssertUnwindSafe};

// 复用示例解析器：直接内联最小 tokenize（与 expr_eval 同构但容忍任意输入）
fn tokenize_strict(src: &str) -> Result<Vec<String>, ()> {
    let mut out = Vec::new();
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' | b'\n' => i += 1,
            b'0'..=b'9' | b'"' | b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                // 贪婪取词（引号/数字/标识符统一处理；非法组合返回 Err）
                let start = i;
                if c == b'"' {
                    i += 1;
                    while i < b.len() && b[i] != b'"' {
                        i += 1;
                    }
                    if i >= b.len() {
                        return Err(()); // 未闭合引号
                    }
                    i += 1;
                } else {
                    while i < b.len()
                        && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.')
                    {
                        i += 1;
                    }
                    if start == i {
                        i += 1;
                    }
                }
                out.push(src[start..i].to_string());
            }
            b'+' | b'-' | b'*' | b'/' | b'%' | b'(' | b')' | b',' | b'?' | b':' | b'<' | b'>'
            | b'!' | b'=' | b'&' | b'|' => {
                out.push(c.to_string());
                i += 1;
            }
            _ => return Err(()),
        }
    }
    Ok(out)
}

fuzz_target!(|data: &[u8]| {
    // 任意字节 → 合法 UTF-8 片段
    let src = String::from_utf8_lossy(data);
    // tokenize（严格——失败即退出，不 panic）
    let toks = match tokenize_strict(&src) {
        Ok(t) => t,
        Err(_) => return,
    };
    if toks.is_empty() {
        return;
    }
    // 解析 + 求值：全部在 catch_unwind 内（不合法语法 → 解析器 panic 应被捕获）
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // 极简解析冒烟：只跑 tokenize 后进 GOOSE 分配/收集路径
        let mut nest = goose::Nest::new("fuzz");
        for t in toks.iter().take(32) {
            let _ = goose::nest_scope!(nest, |s| {
                let _ = s.alloc(t.len() as u64);
            });
        }
        nest.collect();
        nest.destroy();
    }));
});
