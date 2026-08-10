//! 值系统：Django/pongo2 语义的 Value（Int/Float/Str/Bool/Nil/List/Map）。
//! 字符串化规则与 Django 一致（Nil → 空串；Bool → true/false；Float 去尾零）。

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    Nil,
    List(Vec<Value>),
    Map(HashMap<String, Value>),
}

impl Value {
    /// Django 语义字符串化：Nil → ""；Bool → "true"/"false"；Float 去尾零（3.0 → "3"）；List → join(", ")。
    pub fn fmt(&self) -> String {
        match self {
            Value::Int(v) => v.to_string(),
            Value::Float(v) => {
                if v.fract() == 0.0 && v.abs() < 1e15 {
                    format!("{}", *v as i64)
                } else {
                    format!("{v}")
                }
            }
            Value::Str(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Nil => String::new(),
            Value::List(l) => l.iter().map(|v| v.fmt()).collect::<Vec<_>>().join(", "),
            Value::Map(m) => {
                let mut ks: Vec<&String> = m.keys().collect();
                ks.sort();
                ks.iter()
                    .map(|k| format!("{}: {}", k, m[*k].fmt()))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
    }

    /// Django truthiness：空串/0/空列表/空 map/Nil/false 为假。
    pub fn truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Nil => false,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::List(l) => !l.is_empty(),
            Value::Map(m) => !m.is_empty(),
        }
    }

    pub fn as_int(&self) -> i64 {
        match self {
            Value::Int(v) => *v,
            Value::Float(v) => *v as i64,
            Value::Bool(b) => *b as i64,
            Value::Str(s) => s.parse().unwrap_or(0),
            _ => 0,
        }
    }
    pub fn as_num(&self) -> f64 {
        match self {
            Value::Int(v) => *v as f64,
            Value::Float(v) => *v,
            Value::Str(s) => s.parse().unwrap_or(0.0),
            _ => 0.0,
        }
    }
    /// 点路径/索引/键访问。key 为当前段。
    pub fn get(&self, key: &str) -> Value {
        match self {
            Value::Map(m) => m.get(key).cloned().unwrap_or(Value::Nil),
            Value::List(l) => {
                if let Ok(i) = key.parse::<usize>() {
                    l.get(i).cloned().unwrap_or(Value::Nil)
                } else {
                    Value::Nil
                }
            }
            _ => Value::Nil,
        }
    }

    /// 长度（Django length 语义）。
    pub fn len(&self) -> i64 {
        match self {
            Value::Str(s) => s.chars().count() as i64,
            Value::List(l) => l.len() as i64,
            Value::Map(m) => m.len() as i64,
            _ => 0,
        }
    }

    /// slice（Django slice 过滤器）。
    pub fn slice(&self, start: i64, end: i64) -> Value {
        match self {
            Value::Str(s) => {
                let chars: Vec<char> = s.chars().collect();
                let (a, b) = norm_slice(start, end, chars.len());
                Value::Str(chars[a..b].iter().collect())
            }
            Value::List(l) => {
                let (a, b) = norm_slice(start, end, l.len());
                Value::List(l[a..b].to_vec())
            }
            other => other.clone(),
        }
    }
}

fn norm_slice(start: i64, end: i64, len: usize) -> (usize, usize) {
    let a = if start < 0 {
        (len as i64 + start).max(0)
    } else {
        start.min(len as i64)
    } as usize;
    let b = if end < 0 {
        (len as i64 + end).max(0)
    } else {
        end.min(len as i64)
    } as usize;
    if b < a {
        (a, a)
    } else {
        (a, b)
    }
}

/// 构造 Map 的便捷函数（测试/渲染用）。
pub fn map(pairs: &[(&str, Value)]) -> Value {
    Value::Map(
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
    )
}
