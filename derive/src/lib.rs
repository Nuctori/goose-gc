//! `#[derive(Trace)]` — GOOSE 混合精确路径的可选 opt-in 派生宏。
//!
//! 为 struct 生成 `::goose::Trace` 实现：遍历所有 **GC 引用字段**，
//! 其余字段跳过（零侵入保持——普通类型不需要此宏，走保守扫描）。
//!
//! 支持的字段类型（精确路径）：
//! - `Gc<T>` / `Option<Gc<T>>` / `Vec<Gc<T>>`
//! - `*mut T` / `Option<*mut T>` / `Vec<*mut T>`（保守访问值）
//!
//! 其余类型（String/i32/Vec<u8>/…）不参与 trace，随宿主对象生死。

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{parse_macro_input, Data, DeriveInput, Fields, Type};

/// 递归收集某字段的访问语句。`access` 是访问该字段的表达式（如 `&self.weapon` 或 `__elem`）。
fn collect_visits(ty: &Type, access: &TokenStream2, out: &mut Vec<TokenStream2>) {
    match ty {
        Type::Path(p) => {
            let seg = p.path.segments.last().unwrap();
            match seg.ident.to_string().as_str() {
                "Option" => {
                    if let syn::PathArguments::AngleBracketed(args) = &seg.arguments {
                        if let Some(syn::GenericArgument::Type(inner)) = args.args.first() {
                            // 包一层 if let Some
                            let inner_access = quote! { __opt };
                            let mut inner_visits = Vec::new();
                            collect_visits(inner, &inner_access, &mut inner_visits);
                            out.push(quote! {
                                if let Some(__opt) = #access {
                                    #( #inner_visits )*
                                }
                            });
                        }
                    }
                }
                "Gc" | "GC" => {
                    out.push(quote! { __v.visit(#access); });
                }
                "Vec" => {
                    if let syn::PathArguments::AngleBracketed(args) = &seg.arguments {
                        if let Some(syn::GenericArgument::Type(inner)) = args.args.first() {
                            let elem_access = quote! { __elem };
                            let mut elem_visits = Vec::new();
                            collect_visits(inner, &elem_access, &mut elem_visits);
                            out.push(quote! {
                                for __elem in #access {
                                    #( #elem_visits )*
                                }
                            });
                        }
                    }
                }
                _ => {
                    // 非 GC 字段：跳过
                }
            }
        }
        Type::Ptr(_) => {
            // *mut T / Option<*mut T>（Option 已在上面包好）：保守访问值
            out.push(quote! { __v.visit_raw(#access as *mut u8); });
        }
        _ => {}
    }
}

#[proc_macro_derive(Trace)]
pub fn derive_trace(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;

    let visits = match &input.data {
        Data::Struct(s) => match &s.fields {
            Fields::Named(fields) => {
                let mut all = Vec::new();
                for f in &fields.named {
                    let fname = f.ident.as_ref().unwrap();
                    let access = quote! { &self.#fname };
                    collect_visits(&f.ty, &access, &mut all);
                }
                all
            }
            Fields::Unnamed(_) | Fields::Unit => Vec::new(),
        },
        Data::Enum(_) | Data::Union(_) => {
            return syn::Error::new_spanned(
                name,
                "GOOSE: #[derive(Trace)] 仅支持 struct（枚举/联合请实现 Trace trait）",
            )
            .to_compile_error()
            .into();
        }
    };

    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    quote! {
        unsafe impl #impl_generics ::goose::Trace for #name #ty_generics #where_clause {
            fn trace(&self, __v: &mut ::goose::GcVisitor<'_>) {
                #( #visits )*
            }
        }
    }
    .into()
}
