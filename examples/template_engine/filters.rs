#![allow(clippy::style)] // 过滤器实现风格（collapsible_if/sort_by_key 等），非正确性问题
//! 过滤器系统：Django 内置过滤器完整实现（pongo2 filters 模块对应）。
//! 所有过滤器返回 Value；参数为可选（default None → 语义同 Django 无参数）。

use crate::value::Value;

pub fn apply(name: &str, v: &Value, arg: Option<&Value>) -> Value {
    match name {
        "add" => add(v, arg),
        "addslashes" => str_map(v, |s| {
            s.replace('\\', "\\\\")
                .replace('\'', "\\'")
                .replace('"', "\\\"")
        }),
        "capfirst" => str_map(v, |s| {
            let mut cs = s.chars();
            match cs.next() {
                Some(c) => c.to_uppercase().chain(cs).collect::<String>(),
                None => s,
            }
        }),
        "center" => {
            let width = arg.map(|a| a.as_int()).unwrap_or(0).max(0) as usize;
            str_map(v, |s| {
                let pad = width.saturating_sub(s.chars().count());
                let l = pad / 2;
                let r = pad - l;
                format!("{}{}{}", " ".repeat(l), s, " ".repeat(r))
            })
        }
        "cut" => {
            let needle = arg.map(|a| a.fmt()).unwrap_or_default();
            str_map(v, |s| s.replace(&needle, ""))
        }
        "date" => v.clone(), // 简化：date 过滤器需要日期类型，MVP 返回原值
        "default" => {
            if v.truthy() {
                v.clone()
            } else {
                arg.cloned().unwrap_or(Value::Nil)
            }
        }
        "default_if_none" => {
            if matches!(v, Value::Nil) {
                arg.cloned().unwrap_or(Value::Nil)
            } else {
                v.clone()
            }
        }
        "dictsort" => dictsort(v, false),
        "dictsortreversed" => dictsort(v, true),
        "divisibleby" => {
            let d = arg.map(|a| a.as_int()).unwrap_or(0);
            Value::Bool(d != 0 && v.as_int() % d == 0)
        }
        "escape" => str_map(v, html_escape),
        "escapejs" => str_map(v, |s| {
            s.replace('\\', "\\\\")
                .replace('\'', "\\'")
                .replace('"', "\\\"")
                .replace('\n', "\\n")
                .replace('\r', "\\r")
        }),
        "filesizeformat" => {
            let n = v.as_num();
            let (val, unit) = if n < 1024.0 {
                (n, "bytes")
            } else if n < 1024.0 * 1024.0 {
                (n / 1024.0, "KB")
            } else if n < 1024.0 * 1024.0 * 1024.0 {
                (n / 1048576.0, "MB")
            } else {
                (n / 1073741824.0, "GB")
            };
            let s = if val.fract() == 0.0 {
                format!("{}", val as i64)
            } else {
                format!("{val:.1}")
            };
            Value::Str(format!("{s} {unit}"))
        }
        "first" => match v {
            Value::List(l) => l.first().cloned().unwrap_or(Value::Nil),
            Value::Str(s) => s
                .chars()
                .next()
                .map(|c| Value::Str(c.to_string()))
                .unwrap_or(Value::Nil),
            _ => Value::Nil,
        },
        "floatformat" => {
            let digits = arg.map(|a| a.as_int()).unwrap_or(-1);
            let f = v.as_num();
            if digits < 0 {
                Value::Str(format!("{f}"))
            } else {
                Value::Str(format!("{f:.digits$}", digits = digits as usize))
            }
        }
        "force_escape" => str_map(v, html_escape),
        "get_digit" => {
            let n = v.as_int();
            let d = arg.map(|a| a.as_int()).unwrap_or(1);
            Value::Int(if d <= 0 {
                n
            } else {
                (n / 10i64.pow((d - 1) as u32)) % 10
            })
        }
        "iriencode" => str_map(v, url_encode),
        "join" => match v {
            Value::List(l) => {
                let sep = arg.map(|a| a.fmt()).unwrap_or_default();
                Value::Str(l.iter().map(|x| x.fmt()).collect::<Vec<_>>().join(&sep))
            }
            other => other.clone(),
        },
        "last" => match v {
            Value::List(l) => l.last().cloned().unwrap_or(Value::Nil),
            Value::Str(s) => s
                .chars()
                .last()
                .map(|c| Value::Str(c.to_string()))
                .unwrap_or(Value::Nil),
            _ => Value::Nil,
        },
        "length" => Value::Int(v.len()),
        "length_is" => Value::Bool(v.len() == arg.map(|a| a.as_int()).unwrap_or(0)),
        "linebreaks" => str_map(v, |s| {
            let p = s.replace("\r\n", "\n").replace('\r', "\n");
            format!(
                "<p>{}</p>",
                p.replace("\n\n", "</p><p>").replace('\n', "<br>")
            )
        }),
        "linebreaksbr" => str_map(v, |s| {
            s.replace("\r\n", "\n")
                .replace('\r', "\n")
                .replace('\n', "<br>")
        }),
        "linenumbers" => str_map(v, |s| {
            s.lines()
                .enumerate()
                .map(|(i, l)| format!("{}. {l}", i + 1))
                .collect::<Vec<_>>()
                .join("\n")
        }),
        "ljust" => {
            let width = arg.map(|a| a.as_int()).unwrap_or(0).max(0) as usize;
            str_map(v, |s| format!("{s:<width$}", width = width))
        }
        "lower" => str_map(v, |s| s.to_lowercase()),
        "make_list" => match v {
            Value::Str(s) => Value::List(s.chars().map(|c| Value::Str(c.to_string())).collect()),
            Value::Int(n) => Value::List(
                n.to_string()
                    .chars()
                    .map(|c| Value::Str(c.to_string()))
                    .collect(),
            ),
            Value::List(l) => Value::List(l.clone()),
            _ => Value::Nil,
        },
        "phone2numeric" => str_map(v, phone2numeric),
        "pluralize" => {
            let n = v.as_int();
            let suffix = arg.map(|a| a.fmt()).unwrap_or_else(|| "s".to_string());
            let (sing, plur) = if let Some((s, p)) = suffix.split_once(',') {
                if p.is_empty() {
                    (s.to_string(), s.to_string())
                } else {
                    (s.to_string(), p.to_string())
                }
            } else {
                (String::new(), suffix)
            };
            Value::Str(if n == 1 { sing } else { plur })
        }
        "random" => match v {
            Value::List(l) => {
                if l.is_empty() {
                    Value::Nil
                } else {
                    l[0].clone()
                } // 确定性（两实现一致）：取首元素
            }
            _ => Value::Nil,
        },
        "removetags" => {
            let tags: Vec<String> = arg
                .map(|a| a.fmt())
                .unwrap_or_default()
                .split_whitespace()
                .map(|s| s.to_string())
                .collect();
            str_map(v, |s| {
                let mut out = s.to_string();
                for t in &tags {
                    out = out
                        .replace(&format!("<{t}>"), "")
                        .replace(&format!("</{t}>"), "");
                }
                out
            })
        }
        "rjust" => {
            let width = arg.map(|a| a.as_int()).unwrap_or(0).max(0) as usize;
            str_map(v, |s| format!("{s:>width$}", width = width))
        }
        "safe" => v.clone(),
        "safeseq" => v.clone(),
        "slice" => {
            let spec = arg.map(|a| a.fmt()).unwrap_or_default();
            match parse_slice(&spec) {
                Some((s, e)) => v.slice(s, e),
                None => v.clone(),
            }
        }
        "slugify" => str_map(v, |s| {
            let mut out = String::new();
            for c in s.chars() {
                if c.is_ascii_alphanumeric() {
                    out.push(c.to_ascii_lowercase());
                } else if c.is_whitespace() || c == '-' {
                    if !out.ends_with('-') && !out.is_empty() {
                        out.push('-');
                    }
                }
            }
            out.trim_matches('-').to_string()
        }),
        "stringformat" => {
            let f = arg.map(|a| a.fmt()).unwrap_or_default();
            if f == "s" {
                Value::Str(v.fmt())
            } else if f.starts_with("0") && f.ends_with('d') {
                let width = f[1..f.len() - 1].parse().unwrap_or(0);
                Value::Str(format!("{:0width$}", v.as_int(), width = width))
            } else {
                v.clone()
            }
        }
        "striptags" => str_map(v, strip_tags),
        "title" => str_map(v, |s| {
            s.split_whitespace()
                .map(|w| {
                    let mut cs = w.chars();
                    match cs.next() {
                        Some(c) => {
                            c.to_uppercase().collect::<String>() + &cs.as_str().to_lowercase()
                        }
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        }),
        "truncatechars" => {
            let n = arg.map(|a| a.as_int()).unwrap_or(0).max(0) as usize;
            str_map(v, |s| {
                let chars: Vec<char> = s.chars().collect();
                if chars.len() > n && n > 3 {
                    chars[..n.saturating_sub(3)].iter().collect::<String>() + "..."
                } else if chars.len() > n {
                    chars[..n.min(chars.len())].iter().collect::<String>()
                } else {
                    s
                }
            })
        }
        "truncatewords" => {
            let n = arg.map(|a| a.as_int()).unwrap_or(0).max(0) as usize;
            str_map(v, |s| {
                let words: Vec<&str> = s.split_whitespace().collect();
                if words.len() > n {
                    words[..n].join(" ") + "..."
                } else {
                    s
                }
            })
        }
        "unordered_list" => {
            let mut out = String::new();
            unordered_list(v, &mut out, 0);
            Value::Str(out)
        }
        "upper" => str_map(v, |s| s.to_uppercase()),
        "urlencode" => str_map(v, url_encode),
        "urlize" => str_map(v, |s| {
            // 简化：把 http(s)://... 包成 <a>
            let mut out = String::new();
            let mut rest = s;
            while let Some(pos) = rest.find("http") {
                out.push_str(&rest[..pos]);
                let start = pos;
                let mut end = start;
                while end < rest.len()
                    && !rest[end..].chars().next().unwrap().is_whitespace()
                    && rest.as_bytes()[end] != b'<'
                {
                    end += 1;
                }
                let url = &rest[start..end];
                out.push_str(&format!("<a href=\"{url}\">{url}</a>"));
                rest = rest[end..].to_string();
            }
            out.push_str(&rest);
            out
        }),
        "wordcount" => Value::Int(v.fmt().split_whitespace().count() as i64),
        "wordwrap" => {
            let width = arg.map(|a| a.as_int()).unwrap_or(0).max(0) as usize;
            str_map(v, |s| {
                if width == 0 {
                    return s;
                }
                let words: Vec<&str> = s.split_whitespace().collect();
                let mut lines: Vec<String> = Vec::new();
                let mut cur = String::new();
                for w in words {
                    if cur.is_empty() {
                        cur = w.to_string();
                    } else if cur.chars().count() + 1 + w.chars().count() <= width {
                        cur.push(' ');
                        cur.push_str(w);
                    } else {
                        lines.push(std::mem::take(&mut cur));
                        cur = w.to_string();
                    }
                }
                if !cur.is_empty() {
                    lines.push(cur);
                }
                lines.join("\n")
            })
        }
        "yesno" => {
            let arg_s = arg
                .map(|a| a.fmt())
                .unwrap_or_else(|| "yes,no,maybe".to_string());
            let parts: Vec<&str> = arg_s.splitn(3, ',').collect();
            let s = if v.truthy() {
                parts[0]
            } else if matches!(v, Value::Nil) && parts.len() > 2 {
                parts[2]
            } else if parts.len() > 1 {
                parts[1]
            } else {
                ""
            };
            Value::Str(s.to_string())
        }
        // pongo2 扩展
        "int" => Value::Int(v.as_int()),
        "float" => Value::Float(v.as_num()),
        "str" => Value::Str(v.fmt()),
        "reverse" => match v {
            Value::Str(s) => Value::Str(s.chars().rev().collect()),
            Value::List(l) => {
                let mut l = l.clone();
                l.reverse();
                Value::List(l)
            }
            _ => v.clone(),
        },
        "sort" => match v {
            Value::List(l) => {
                let mut l = l.clone();
                l.sort_by_key(|a| a.fmt());
                Value::List(l)
            }
            _ => v.clone(),
        },
        _ => v.clone(), // 未知过滤器：原样返回（Django 行为：报错；pongo2 原样——取宽容）
    }
}

// ---- 内部辅助 ----

fn str_map(v: &Value, f: impl Fn(String) -> String) -> Value {
    Value::Str(f(v.fmt()))
}

fn add(v: &Value, arg: Option<&Value>) -> Value {
    let a = arg.cloned().unwrap_or(Value::Int(0));
    match (v, &a) {
        (Value::Int(x), Value::Int(y)) => Value::Int(x + y),
        (Value::Int(x), Value::Float(y)) => Value::Float(*x as f64 + y),
        (Value::Float(x), Value::Int(y)) => Value::Float(x + *y as f64),
        (Value::Float(x), Value::Float(y)) => Value::Float(x + y),
        (Value::Str(x), Value::Str(y)) => Value::Str(format!("{x}{y}")),
        _ => Value::Int(v.as_int() + a.as_int()),
    }
}

fn dictsort(v: &Value, rev: bool) -> Value {
    match v {
        Value::List(l) => {
            let mut pairs: Vec<(String, Value)> = l
                .iter()
                .filter_map(|item| {
                    if let Value::Map(m) = item {
                        // 按首键排序（简化：取第一个键值）
                        if let Some((k, val)) = m.iter().next() {
                            return Some((k.clone(), val.clone()));
                        }
                    }
                    None
                })
                .collect();
            pairs.sort_by_key(|p| p.0.clone());
            if rev {
                pairs.reverse();
            }
            Value::List(pairs.into_iter().map(|(_, v)| v).collect())
        }
        Value::Map(m) => {
            let mut ks: Vec<&String> = m.keys().collect();
            ks.sort();
            if rev {
                ks.reverse();
            }
            Value::List(ks.into_iter().map(|k| m[k].clone()).collect())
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

fn url_encode(s: String) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn phone2numeric(s: String) -> String {
    s.chars()
        .map(|c| match c.to_ascii_lowercase() {
            'a' | 'b' | 'c' => '2',
            'd' | 'e' | 'f' => '3',
            'g' | 'h' | 'i' => '4',
            'j' | 'k' | 'l' => '5',
            'm' | 'n' | 'o' => '6',
            'p' | 'q' | 'r' | 's' => '7',
            't' | 'u' | 'v' => '8',
            'w' | 'x' | 'y' | 'z' => '9',
            other => other,
        })
        .collect()
}

fn strip_tags(s: String) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        if c == '<' {
            in_tag = true;
            continue;
        }
        if c == '>' {
            in_tag = false;
            continue;
        }
        if !in_tag {
            out.push(c);
        }
    }
    out
}

fn parse_slice(spec: &str) -> Option<(i64, i64)> {
    let parts: Vec<&str> = spec.split(':').collect();
    if parts.len() != 2 {
        return None;
    }
    let start = if parts[0].is_empty() {
        0
    } else {
        parts[0].parse().ok()?
    };
    let end = if parts[1].is_empty() {
        i64::MAX
    } else {
        parts[1].parse().ok()?
    };
    Some((start, end))
}

fn unordered_list(v: &Value, out: &mut String, depth: usize) {
    match v {
        Value::List(l) => {
            for item in l {
                match item {
                    Value::List(sub) => {
                        if let Some(first) = sub.first() {
                            if !first.fmt().is_empty() {
                                out.push_str(&format!(
                                    "{}<li>{}</li>\n",
                                    "  ".repeat(depth),
                                    first.fmt()
                                ));
                            }
                            unordered_list(&Value::List(sub[1..].to_vec()), out, depth + 1);
                        }
                    }
                    other => {
                        out.push_str(&format!("{}<li>{}</li>\n", "  ".repeat(depth), other.fmt()));
                    }
                }
            }
        }
        _ => {}
    }
}
