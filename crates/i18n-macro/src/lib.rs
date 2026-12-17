use proc_macro::{Literal, TokenStream, TokenTree};

/// `t!("文字")` 得到 `&'static str`；`t!("共 {n} 笔", …)` 等同 `format!`。
/// 编译时把模板转成繁体，运行时按语言二选一。填入的参数（标题、姓名等）不经过任何转换。
#[proc_macro]
pub fn t(input: TokenStream) -> TokenStream {
    let mut it = input.into_iter();
    let Some(TokenTree::Literal(lit)) = it.next() else { panic!("t! 的第一个参数必须是字符串") };
    let rest: TokenStream = it.collect();
    let src = lit.to_string();
    let mut hk: Literal = finance_i18n::to_hk(&src).parse().expect("字符串");
    hk.set_span(lit.span()); // 让 {name} 仍能取到调用处的变量
    let format = !rest.is_empty() || src.contains('{');
    let arm = |l: Literal| -> TokenStream {
        let l: TokenStream = TokenTree::Literal(l).into();
        if !format { return l; }
        let mut args = l;
        args.extend(rest.clone());
        let mut out: TokenStream = "::std::format!".parse().unwrap();
        out.extend([TokenTree::Group(proc_macro::Group::new(proc_macro::Delimiter::Parenthesis, args))]);
        out
    };
    let brace = |t| TokenTree::Group(proc_macro::Group::new(proc_macro::Delimiter::Brace, t));
    let mut out: TokenStream = "if crate::lang::trad()".parse().unwrap();
    out.extend([brace(arm(hk))]);
    out.extend("else".parse::<TokenStream>().unwrap());
    out.extend([brace(arm(lit))]);
    TokenTree::Group(proc_macro::Group::new(proc_macro::Delimiter::Parenthesis, out)).into()
}
