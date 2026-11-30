//! Verified names from Rulecheck's original Go selector vocabulary which
//! have an equivalent in the Gaijin syntax grammar.
use tree_sitter::Node;

pub(super) fn validation_kind(name: &str) -> &str {
    match name {
        "func_literal" => "function_literal",
        "argument_list" => "arguments",
        "inc_statement" | "dec_statement" => "inc_dec_statement",
        _ => name,
    }
}

pub(super) fn kind_matches(node: Node<'_>, name: &str) -> bool {
    if node.kind() != validation_kind(name) {
        return false;
    }
    let operator = match name {
        "inc_statement" => "++",
        "dec_statement" => "--",
        _ => return true,
    };
    node.child_by_field_name("operator")
        .is_some_and(|child| child.kind() == operator)
}

pub(super) fn validation_field(name: &str) -> &str {
    match name {
        "alternative" => "else",
        "consequence" => "body",
        "initializer" => "init_statement",
        "update" => "post_statement",
        _ => name,
    }
}

pub(super) fn field_name<'a>(node: Node<'_>, name: &'a str) -> &'a str {
    match (node.kind(), name) {
        ("if_statement", "alternative" | "consequence" | "initializer")
        | ("for_clause", "initializer" | "update")
        | ("expression_switch_statement" | "type_switch_statement", "initializer") => {
            validation_field(name)
        }
        _ => name,
    }
}
