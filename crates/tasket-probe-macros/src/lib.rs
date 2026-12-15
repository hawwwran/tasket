//! `locate`, which marks with `tasket_probe::here` each widget an Iced view lays out in a
//! `column!`, `row!`, `stack!` or `grid!`, at the widget's own line and column (plan, Phase 8
//! step 6). A pick of the widget, or of one in it, then tells an agent where it is written.
//!
//! Only those four: Iced turns each of their items into an element with `Element::from`, so
//! any item that compiles there compiles inside `here`. Elsewhere a macro cannot tell what
//! a call takes: `.push` may be a `Vec`'s, and `container` a function of the app's own.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::{ToTokens, quote, quote_spanned};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit_mut::VisitMut;
use syn::{Expr, Item, Macro, Token};

/// Marks the widgets of the function, `impl` block or inline module it is put on. An app
/// puts it under its own feature, as it does `tasket_probe::here`:
///
/// ```ignore
/// #[cfg_attr(feature = "tasket", tasket_probe_macros::locate)]
/// fn view(&self) -> Element<'_, Message> {
///     column![text("Notes"), button("Clear").on_press(Message::Clear)].into()
/// }
/// ```
///
/// The marks call `::tasket_probe::here`, so the app takes tasket-probe under that name.
#[proc_macro_attribute]
pub fn locate(arguments: TokenStream, item: TokenStream) -> TokenStream {
    rewrite(arguments.into(), item.into()).into()
}

fn rewrite(arguments: Tokens, item: Tokens) -> Tokens {
    if !arguments.is_empty() {
        return syn::Error::new(arguments.span(), "locate takes no arguments").to_compile_error();
    }
    let mut item: Item = match syn::parse2(item) {
        Ok(item) => item,
        Err(error) => return error.to_compile_error(),
    };
    Marks.visit_item_mut(&mut item);
    item.into_token_stream()
}

const LAYOUTS: [&str; 4] = ["column", "row", "stack", "grid"];

struct Marks;

impl VisitMut for Marks {
    fn visit_macro_mut(&mut self, layout: &mut Macro) {
        let named = layout
            .path
            .segments
            .last()
            .map(|last| last.ident.to_string());
        if !named.is_some_and(|name| LAYOUTS.contains(&name.as_str())) {
            return;
        }
        // An item that is no expression leaves the macro as it was, for Iced to report.
        let Ok(items) = layout.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated)
        else {
            return;
        };
        let marked = items.into_iter().map(|mut item| {
            self.visit_expr_mut(&mut item);
            mark(item)
        });
        layout.tokens = quote!(#(#marked),*);
    }
}

/// The item inside `here`, with the item's own place. On a stable compiler a span is that
/// of its first token, so the place is where the item starts.
fn mark(item: Expr) -> Tokens {
    if spacer(&item) {
        return item.into_token_stream();
    }
    let place = item.span();
    quote_spanned!(place=> ::tasket_probe::here(#item))
}

/// Iced's space and rule report nothing of themselves, so a marked one would stand as a
/// widget in the picker, and a click between two widgets would pick the space between them.
fn spacer(item: &Expr) -> bool {
    let mut root = item;
    while let Expr::MethodCall(call) = root {
        root = &call.receiver;
    }
    let Expr::Call(call) = root else {
        return false;
    };
    let Expr::Path(path) = call.func.as_ref() else {
        return false;
    };
    let names: Vec<String> = path
        .path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect();
    let last = names.last().map(String::as_str);
    let before = names.len().checked_sub(2).map(|at| names[at].as_str());
    matches!(
        last,
        Some("space" | "horizontal_space" | "vertical_space" | "horizontal_rule" | "vertical_rule")
    ) || matches!(before, Some("space" | "Space" | "rule" | "Rule"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewritten(item: Tokens) -> String {
        rewrite(Tokens::new(), item).to_string()
    }

    #[test]
    fn each_item_of_a_layout_is_marked_and_nested_layouts_too() {
        let view = quote! {
            fn view(&self) -> Element<'_, Message> {
                column![
                    text("Notes"),
                    row![button("Add").on_press(Message::Add), self.draft(),],
                ]
                .into()
            }
        };
        let marked = quote! {
            fn view(&self) -> Element<'_, Message> {
                column![
                    ::tasket_probe::here(text("Notes")),
                    ::tasket_probe::here(row![
                        ::tasket_probe::here(button("Add").on_press(Message::Add)),
                        ::tasket_probe::here(self.draft())
                    ])
                ]
                .into()
            }
        };
        assert_eq!(rewritten(view), marked.to_string());
    }

    #[test]
    fn layouts_in_closures_arms_and_methods_are_found() {
        let view = quote! {
            impl App {
                fn list(&self) -> Element<'_, Message> {
                    let rows = self.notes.iter().map(|note| row![text(note)].into());
                    match self.mode {
                        Mode::Empty => iced::widget::stack![text("None")].into(),
                        Mode::Full => Column::with_children(rows).into(),
                    }
                }
            }
        };
        let marked = quote! {
            impl App {
                fn list(&self) -> Element<'_, Message> {
                    let rows = self
                        .notes
                        .iter()
                        .map(|note| row![::tasket_probe::here(text(note))].into());
                    match self.mode {
                        Mode::Empty => iced::widget::stack![::tasket_probe::here(text("None"))].into(),
                        Mode::Full => Column::with_children(rows).into(),
                    }
                }
            }
        };
        assert_eq!(rewritten(view), marked.to_string());
    }

    #[test]
    fn spaces_rules_empty_layouts_and_other_macros_stay_as_they_are() {
        let view = quote! {
            fn view() -> Element<'static, Message> {
                let words = format!("{} notes", 2);
                let all = vec![text("a")];
                column![]
                    .push(row![
                        space(),
                        space::horizontal().width(10),
                        Space::new(),
                        rule::horizontal(1),
                        horizontal_space(),
                        text(words),
                    ])
                    .into()
            }
        };
        let marked = quote! {
            fn view() -> Element<'static, Message> {
                let words = format!("{} notes", 2);
                let all = vec![text("a")];
                column![]
                    .push(row![
                        space(),
                        space::horizontal().width(10),
                        Space::new(),
                        rule::horizontal(1),
                        horizontal_space(),
                        ::tasket_probe::here(text(words))
                    ])
                    .into()
            }
        };
        assert_eq!(rewritten(view), marked.to_string());
    }

    #[test]
    fn arguments_and_what_is_no_item_are_refused() {
        let refused = rewrite(
            quote!(deep),
            quote!(
                fn view() {}
            ),
        );
        assert!(refused.to_string().contains("locate takes no arguments"));
        let refused = rewritten(quote!(let x = 1;));
        assert!(refused.contains("compile_error"), "{refused}");
    }
}
