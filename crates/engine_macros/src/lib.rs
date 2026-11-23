//! derive 매크로: `#[derive(Component)]`, `#[derive(Reflect)]`.
//!
//! UE 대응: UHT(Unreal Header Tool). UE는 별도 도구가 헤더를 읽어 `.generated.h`를 만들지만,
//! Rust는 컴파일러가 이 매크로를 실행해 그 자리에 코드를 생성한다. 빌드 단계가 따로 없다.
//!
//! 지원 범위 (M1): 이름 있는 필드 구조체, 튜플 구조체, 유닛 구조체, enum(유닛·튜플·구조체 변형).
//! 제네릭 타입은 아직 지원하지 않는다 (컴파일 에러로 알림).
//! 필드 속성: `#[reflect(skip)]` — 값 트리·스키마에서 제외, 읽을 때 `Default::default()`.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote};
use syn::{Attribute, Data, DeriveInput, Fields, LitStr, parse_macro_input};

/// 컴포넌트로 표시한다: `impl Component for T {}`.
#[proc_macro_derive(Component)]
pub fn derive_component(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;
    let ecs = crate_path("engine_ecs", "ecs");
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    quote! {
        impl #impl_generics #ecs::Component for #name #ty_generics #where_clause {}
    }
    .into()
}

/// 리플렉션 구현을 생성한다: 타입 정보 + 값 트리 변환.
#[proc_macro_derive(Reflect, attributes(reflect))]
pub fn derive_reflect(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match reflect(&input) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

/// 생성 코드가 참조할 크레이트 경로.
/// 그 크레이트 자신이면 `crate`, 직접 의존하면 `::engine_xxx`, 아니면 파사드 `::engine::xxx`.
/// (bevy의 `BevyManifest`와 같은 방식: 호출한 쪽 Cargo.toml을 읽는다.)
fn crate_path(name: &str, facade_module: &str) -> Tokens {
    if std::env::var("CARGO_PKG_NAME").is_ok_and(|pkg| pkg == name) {
        return quote!(crate);
    }
    let manifest = std::env::var("CARGO_MANIFEST_DIR")
        .ok()
        .and_then(|dir| std::fs::read_to_string(std::path::Path::new(&dir).join("Cargo.toml")).ok())
        .unwrap_or_default();
    let direct = manifest.lines().any(|line| {
        line.trim_start()
            .strip_prefix(name)
            .is_some_and(|rest| rest.trim_start().starts_with(['=', '.']))
    });
    if direct {
        let ident = format_ident!("{name}");
        quote!(::#ident)
    } else {
        let module = format_ident!("{facade_module}");
        quote!(::engine::#module)
    }
}

fn docs(attrs: &[Attribute]) -> String {
    let lines: Vec<String> = attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .filter_map(|a| match &a.meta {
            syn::Meta::NameValue(nv) => match &nv.value {
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(s),
                    ..
                }) => Some(s.value().trim().to_owned()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    lines.join("\n").trim().to_owned()
}

fn is_skipped(attrs: &[Attribute]) -> syn::Result<bool> {
    let mut skip = false;
    for attr in attrs.iter().filter(|a| a.path().is_ident("reflect")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("skip") {
                skip = true;
                Ok(())
            } else {
                Err(meta.error("알 수 없는 reflect 속성 (지원: skip)"))
            }
        })?;
    }
    Ok(skip)
}

/// 필드 목록 하나에 대한 생성 재료.
struct FieldSet {
    /// 타입 정보용 `FieldInfo` 배열 원소들.
    infos: Vec<Tokens>,
    /// 값 트리로 만드는 식 (구조체: (이름, 값) 쌍 / 튜플: 값).
    to_value: Vec<Tokens>,
    /// 값 트리에서 필드를 만드는 식 (생성자 안에 들어갈 `name: expr` 또는 `expr`).
    from_value: Vec<Tokens>,
    named: bool,
    len: usize,
}

/// `access(i, ident)`: 필드에 접근하는 식을 만든다 (`self.x` 또는 바인딩된 변수 `f0`).
fn field_set(
    fields: &Fields,
    r: &Tokens,
    type_name: &str,
    access: &dyn Fn(usize, Option<&syn::Ident>) -> Tokens,
    source: &Tokens,
) -> syn::Result<FieldSet> {
    let named = matches!(fields, Fields::Named(_));
    let mut set = FieldSet {
        infos: Vec::new(),
        to_value: Vec::new(),
        from_value: Vec::new(),
        named,
        len: 0,
    };
    let reflected: usize = fields
        .iter()
        .map(|f| is_skipped(&f.attrs).map(|s| usize::from(!s)))
        .sum::<syn::Result<usize>>()?;
    let mut slot = 0usize;
    for (i, field) in fields.iter().enumerate() {
        let skip = is_skipped(&field.attrs)?;
        let ty = &field.ty;
        let ident = field.ident.as_ref();
        let get = access(i, ident);
        let name_str = ident.map_or_else(|| i.to_string(), ToString::to_string);
        let type_str: String = quote!(#ty)
            .to_string()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let doc = docs(&field.attrs);
        let build = if skip {
            quote!(::core::default::Default::default())
        } else if named {
            quote!(#r::__private::field::<#ty>(#source, #name_str, #type_name)?)
        } else {
            quote!(#r::__private::item::<#ty>(#source, #slot)?)
        };
        set.from_value.push(match ident {
            Some(ident) => quote!(#ident: #build),
            None => build,
        });
        if skip {
            continue;
        }
        set.infos.push(quote! {
            #r::FieldInfo {
                name: #name_str,
                type_name: #type_str,
                docs: #doc,
                type_info: <#ty as #r::Reflect>::type_info,
            }
        });
        set.to_value.push(if named {
            quote!((::std::string::String::from(#name_str), #r::Reflect::to_value(#get)))
        } else {
            quote!(#r::Reflect::to_value(#get))
        });
        slot += 1;
    }
    set.len = reflected;
    Ok(set)
}

fn reflect(input: &DeriveInput) -> syn::Result<Tokens> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "#[derive(Reflect)]는 아직 제네릭 타입을 지원하지 않습니다",
        ));
    }
    let r = crate_path("engine_reflect", "reflect");
    let name = &input.ident;
    let name_str = name.to_string();
    let type_docs = docs(&input.attrs);
    let type_name = LitStr::new(&name_str, name.span());

    let (kind, to_value, from_value) = match &input.data {
        Data::Struct(data) => {
            let src = quote!(__fields);
            let set = field_set(
                &data.fields,
                &r,
                &name_str,
                &|i, ident| {
                    if let Some(ident) = ident {
                        quote!(&self.#ident)
                    } else {
                        let index = syn::Index::from(i);
                        quote!(&self.#index)
                    }
                },
                &src,
            )?;
            let FieldSet {
                infos,
                to_value,
                from_value,
                named,
                len,
            } = set;
            match &data.fields {
                Fields::Named(_) => (
                    quote!(#r::TypeKind::Struct(&[#(#infos),*])),
                    quote!(#r::Value::Struct(::std::vec![#(#to_value),*])),
                    quote! {
                        let __fields = #r::__private::struct_fields(value, #type_name)?;
                        ::core::result::Result::Ok(Self { #(#from_value),* })
                    },
                ),
                Fields::Unnamed(_) => {
                    let _ = named;
                    (
                        quote!(#r::TypeKind::TupleStruct(&[#(#infos),*])),
                        quote!(#r::Value::Tuple(::std::vec![#(#to_value),*])),
                        quote! {
                            let __fields = #r::__private::tuple_items(value, #type_name, #len)?;
                            ::core::result::Result::Ok(Self(#(#from_value),*))
                        },
                    )
                }
                Fields::Unit => (
                    quote!(#r::TypeKind::Unit),
                    quote!(#r::Value::Unit),
                    quote! {
                        let _ = value;
                        ::core::result::Result::Ok(Self)
                    },
                ),
            }
        }
        Data::Enum(data) => reflect_enum(data, &r, &name_str)?,
        Data::Union(_) => {
            return Err(syn::Error::new_spanned(
                name,
                "#[derive(Reflect)]는 union을 지원하지 않습니다",
            ));
        }
    };

    Ok(quote! {
        impl #r::Reflect for #name {
            fn type_info() -> #r::TypeInfo {
                #r::TypeInfo {
                    name: #type_name,
                    type_path: ::core::concat!(::core::module_path!(), "::", #type_name),
                    docs: #type_docs,
                    kind: #kind,
                }
            }

            fn to_value(&self) -> #r::Value {
                #to_value
            }

            fn from_value(value: &#r::Value) -> ::core::result::Result<Self, #r::ReflectError> {
                #from_value
            }
        }
    })
}

fn reflect_enum(
    data: &syn::DataEnum,
    r: &Tokens,
    type_name: &str,
) -> syn::Result<(Tokens, Tokens, Tokens)> {
    let mut infos = Vec::new();
    let mut to_arms = Vec::new();
    let mut from_arms = Vec::new();
    let src = quote!(__fields);
    for variant in &data.variants {
        let v = &variant.ident;
        let v_str = v.to_string();
        let doc = docs(&variant.attrs);
        let bind = |i: usize, ident: Option<&syn::Ident>| -> Tokens {
            if let Some(ident) = ident {
                quote!(#ident)
            } else {
                let b = format_ident!("__f{i}");
                quote!(#b)
            }
        };
        let set = field_set(&variant.fields, r, type_name, &bind, &src)?;
        let FieldSet {
            infos: field_infos,
            to_value,
            from_value,
            len,
            ..
        } = set;
        match &variant.fields {
            Fields::Unit => {
                infos.push(quote!(#r::VariantInfo { name: #v_str, docs: #doc, kind: #r::VariantKind::Unit }));
                to_arms.push(quote! {
                    Self::#v => #r::Value::Enum {
                        variant: ::std::string::String::from(#v_str),
                        data: ::std::boxed::Box::new(#r::Value::Unit),
                    }
                });
                from_arms.push(quote!(#v_str => ::core::result::Result::Ok(Self::#v)));
            }
            Fields::Unnamed(_) => {
                let binds: Vec<Tokens> = (0..variant.fields.len()).map(|i| bind(i, None)).collect();
                infos.push(quote!(#r::VariantInfo { name: #v_str, docs: #doc, kind: #r::VariantKind::Tuple(&[#(#field_infos),*]) }));
                to_arms.push(quote! {
                    Self::#v(#(#binds),*) => #r::Value::Enum {
                        variant: ::std::string::String::from(#v_str),
                        data: ::std::boxed::Box::new(#r::Value::Tuple(::std::vec![#(#to_value),*])),
                    }
                });
                from_arms.push(quote! {
                    #v_str => {
                        let __fields = #r::__private::tuple_items(__data, #v_str, #len)?;
                        ::core::result::Result::Ok(Self::#v(#(#from_value),*))
                    }
                });
            }
            Fields::Named(fields) => {
                let names: Vec<&syn::Ident> = fields
                    .named
                    .iter()
                    .filter_map(|f| f.ident.as_ref())
                    .collect();
                infos.push(quote!(#r::VariantInfo { name: #v_str, docs: #doc, kind: #r::VariantKind::Struct(&[#(#field_infos),*]) }));
                to_arms.push(quote! {
                    Self::#v { #(#names),* } => #r::Value::Enum {
                        variant: ::std::string::String::from(#v_str),
                        data: ::std::boxed::Box::new(#r::Value::Struct(::std::vec![#(#to_value),*])),
                    }
                });
                from_arms.push(quote! {
                    #v_str => {
                        let __fields = #r::__private::struct_fields(__data, #v_str)?;
                        ::core::result::Result::Ok(Self::#v { #(#from_value),* })
                    }
                });
            }
        }
    }
    let kind = quote!(#r::TypeKind::Enum(&[#(#infos),*]));
    let to_value = quote! {
        match self { #(#to_arms),* }
    };
    let from_value = quote! {
        let (__variant, __data) = #r::__private::enum_parts(value)?;
        let _ = __data;
        match __variant {
            #(#from_arms,)*
            other => ::core::result::Result::Err(#r::ReflectError::UnknownVariant {
                type_name: #type_name,
                variant: ::std::string::String::from(other),
            }),
        }
    };
    Ok((kind, to_value, from_value))
}
