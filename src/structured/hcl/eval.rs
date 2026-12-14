//! Bounded evaluation of source expressions. IDs point into the document
//! arena so a selected literal keeps its location through a reference or loop.
use super::{MAX_DEPTH, PartialString, Res, Tree, Type, Value};
use hcl_edit::expr::{
    BinaryOp, BinaryOperator as Op, Expression, ForExpr, FuncCall, Traversal,
    TraversalOperator as Step, UnaryOp, UnaryOperator,
};
use hcl_edit::template::{Directive, Element, Template};
use hcl_edit::{Decorated, Span};

pub(super) fn boolean(value: bool) -> Value {
    Value::Scalar(value.to_string(), Type::Boolean(value))
}

fn number(n: i64) -> Value {
    Value::Scalar(n.to_string(), Type::Number)
}

fn string(s: String) -> Value {
    Value::Scalar(s, Type::HclString)
}

impl Tree<'_> {
    // Repeated references and nested loops can expand a small source
    // exponentially. Charge work even when the result shares existing IDs.
    pub(super) fn charge(&self, amount: usize) -> Res<()> {
        self.work.set(self.work.get().saturating_add(amount));
        if self.work.get() > 16 * 1024 * 1024 {
            return Err((self.at, "HCL expression evaluation limit exceeded".into()));
        }
        Ok(())
    }

    fn data(&self, id: usize) -> &Value {
        // jsonencode exposes the argument to structured paths only. Its
        // runtime result cannot be used as a list or map by another function.
        if self.encoded.contains(&id) {
            &Value::Opaque("encoded JSON string")
        } else {
            &self.nodes[id].value
        }
    }

    pub(super) fn string(&self, id: usize) -> Option<&str> {
        match self.data(id) {
            Value::Scalar(s, Type::HclString | Type::String) => Some(s),
            _ => None,
        }
    }

    pub(super) fn boolean(&self, id: usize) -> Option<bool> {
        match self.data(id) {
            Value::Scalar(_, Type::Boolean(b)) => Some(*b),
            _ => None,
        }
    }

    fn integer(&self, id: usize) -> Option<i64> {
        match self.data(id) {
            Value::Scalar(s, Type::Number) => s.parse().ok(),
            _ => None,
        }
    }

    pub(super) fn binding(&self, name: &str) -> Option<usize> {
        self.bindings
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, id)| *id)
    }

    pub(super) fn local(&mut self, name: &str, depth: usize) -> Res<Option<usize>> {
        if let Some(id) = self.resolved.get(name) {
            return Ok(*id);
        }
        let Some(&expr) = self.locals.get(name) else {
            return Ok(None);
        };
        self.resolved.insert(name.to_owned(), None);
        // A local cannot capture the caller's loop variables.
        let outer = std::mem::take(&mut self.bindings);
        let id = self.expr(expr, depth)?;
        self.bindings = outer;
        self.resolved.insert(name.to_owned(), Some(id));
        Ok(Some(id))
    }

    fn field(&mut self, id: usize, name: &str) -> Res<Option<usize>> {
        let Value::Mapping(pairs) = self.data(id) else {
            return Ok(None);
        };
        self.charge(pairs.len())?;
        Ok(pairs
            .iter()
            .find_map(|&(k, v)| (self.string(k) == Some(name)).then_some(v)))
    }

    pub(super) fn traverse(&mut self, t: &Traversal, depth: usize) -> Res<usize> {
        let span = t.span().expect("traversal span");
        let mut steps = t.operators.as_slice();
        let root = if matches!(&t.expr, Expression::Variable(v) if v.as_str() == "local" && self.binding("local").is_none())
        {
            let (first, rest) = steps.split_first().expect("nonempty traversal");
            steps = rest;
            match first.value() {
                Step::GetAttr(name) => self.local(name.as_str(), depth + 1)?,
                Step::Index(e) => {
                    let key = self.expr(e, depth + 1)?;
                    match self.string(key).map(str::to_owned) {
                        Some(name) => self.local(&name, depth + 1)?,
                        None => None,
                    }
                }
                _ => None,
            }
        } else {
            Some(self.expr(&t.expr, depth + 1)?)
        };
        if let Some(id) = root
            && let Some(value) = self.steps(id, steps, depth, &span)?
        {
            return Ok(value);
        }
        self.push(Value::Opaque("reference"), span, depth)
    }

    fn steps(
        &mut self,
        mut id: usize,
        steps: &[Decorated<Step>],
        depth: usize,
        span: &std::ops::Range<usize>,
    ) -> Res<Option<usize>> {
        if depth > MAX_DEPTH {
            return Err((span.start, "HCL traversal depth limit exceeded".into()));
        }
        for (i, step) in steps.iter().enumerate() {
            self.charge(1)?;
            let next = match step.value() {
                Step::GetAttr(name) => self.field(id, name.as_str())?,
                Step::Index(e) => {
                    let key = self.expr(e, depth + 1)?;
                    if let Some(name) = self.string(key).map(str::to_owned) {
                        self.field(id, &name)?
                    } else if let (Value::Sequence(items), Some(index)) =
                        (self.data(id), self.integer(key))
                    {
                        items.get(index as usize).copied()
                    } else {
                        None
                    }
                }
                Step::LegacyIndex(index) => match self.data(id) {
                    Value::Sequence(items) => items.get(*index.value() as usize).copied(),
                    _ => None,
                },
                Step::FullSplat(_) | Step::AttrSplat(_) => {
                    let rest = &steps[i + 1..];
                    let n = if matches!(step.value(), Step::AttrSplat(_)) {
                        rest.iter()
                            .take_while(|s| matches!(s.value(), Step::GetAttr(_)))
                            .count()
                    } else {
                        rest.len()
                    };
                    let items = match self.data(id) {
                        Value::Sequence(items) => items.clone(),
                        Value::Opaque(_) => return Ok(None),
                        Value::Scalar(_, Type::Null) => Vec::new(),
                        _ => vec![id],
                    };
                    self.charge(items.len() * 8)?;
                    let mut result = Vec::new();
                    for item in items {
                        let value = match self.steps(item, &rest[..n], depth + 1, span)? {
                            Some(value) => value,
                            None => {
                                self.push(Value::Opaque("splat element"), span.clone(), depth + 1)?
                            }
                        };
                        result.push(value);
                    }
                    let seq = self.push(Value::Sequence(result), span.clone(), depth)?;
                    return self.steps(seq, &rest[n..], depth + 1, span);
                }
            };
            let Some(next) = next else { return Ok(None) };
            id = next;
        }
        Ok(Some(id))
    }

    pub(super) fn unary(&mut self, op: &UnaryOp, depth: usize) -> Res<Value> {
        let id = self.expr(&op.expr, depth)?;
        Ok(match op.operator.value() {
            UnaryOperator::Not => self.boolean(id).map(|v| boolean(!v)),
            UnaryOperator::Neg => self.integer(id).and_then(i64::checked_neg).map(number),
        }
        .unwrap_or(Value::Opaque("unary operation")))
    }

    fn equal(&self, a: usize, b: usize) -> Option<bool> {
        match (self.data(a), self.data(b)) {
            (Value::Scalar(_, Type::Number), Value::Scalar(_, Type::Number)) => {
                Some(self.integer(a)? == self.integer(b)?)
            }
            (Value::Scalar(_, Type::Null), Value::Scalar(_, Type::Null)) => Some(true),
            (Value::Scalar(_, Type::Boolean(x)), Value::Scalar(_, Type::Boolean(y))) => {
                Some(x == y)
            }
            (Value::Scalar(..), Value::Scalar(..)) => {
                Some(self.string(a).is_some() && self.string(a) == self.string(b))
            }
            (Value::Partial(p), _) => p.equals(self.string(b)?),
            (_, Value::Partial(p)) => p.equals(self.string(a)?),
            _ => None,
        }
    }

    pub(super) fn binary(&mut self, op: &BinaryOp, depth: usize) -> Res<Value> {
        let a = self.expr(&op.lhs_expr, depth)?;
        let b = self.expr(&op.rhs_expr, depth)?;
        let operator = *op.operator.value();
        self.charge(self.string(a).map_or(0, str::len) + self.string(b).map_or(0, str::len))?;
        let result = match operator {
            Op::Eq | Op::NotEq => self
                .equal(a, b)
                .map(|equal| boolean(equal == (operator == Op::Eq))),
            Op::And | Op::Or => {
                let decisive = operator == Op::Or;
                match (self.boolean(a), self.boolean(b)) {
                    (Some(x), _) if x == decisive => Some(boolean(decisive)),
                    (_, Some(y)) if y == decisive => Some(boolean(decisive)),
                    (Some(_), Some(_)) => Some(boolean(!decisive)),
                    _ => None,
                }
            }
            _ => self
                .integer(a)
                .zip(self.integer(b))
                .and_then(|(x, y)| match operator {
                    Op::Less => Some(boolean(x < y)),
                    Op::LessEq => Some(boolean(x <= y)),
                    Op::Greater => Some(boolean(x > y)),
                    Op::GreaterEq => Some(boolean(x >= y)),
                    Op::Plus => x.checked_add(y).map(number),
                    Op::Minus => x.checked_sub(y).map(number),
                    Op::Mul => x.checked_mul(y).map(number),
                    Op::Div if x.checked_rem(y) == Some(0) => x.checked_div(y).map(number),
                    Op::Mod => x.checked_rem(y).map(number),
                    _ => None,
                }),
        };
        Ok(result.unwrap_or(Value::Opaque("binary operation")))
    }

    /// HCL iterates object entries by key and tuple elements by index.
    pub(super) fn entries(&mut self, id: usize, depth: usize) -> Res<Option<Vec<(usize, usize)>>> {
        let entries = match self.data(id) {
            Value::Sequence(items) => {
                let items = items.clone();
                self.charge(items.len() * 16)?;
                let span = self.nodes[id].start..self.nodes[id].end;
                let mut entries = Vec::with_capacity(items.len());
                for (i, value) in items.into_iter().enumerate() {
                    let key = self.push(number(i as i64), span.clone(), depth)?;
                    entries.push((key, value));
                }
                entries
            }
            Value::Mapping(pairs) => {
                let mut sorted = pairs.clone();
                self.charge(sorted.len() * 16)?;
                sorted.sort_by_key(|&(k, _)| self.string(k));
                sorted
            }
            _ => return Ok(None),
        };
        Ok(Some(entries))
    }

    fn bind(
        &mut self,
        key: Option<&Decorated<hcl_edit::Ident>>,
        value: &str,
        pair: (usize, usize),
    ) -> Res<()> {
        if let Some(name) = key {
            self.charge(name.as_str().len())?;
            self.bindings.push((name.as_str().into(), pair.0));
        }
        self.charge(value.len())?;
        self.bindings.push((value.into(), pair.1));
        Ok(())
    }

    pub(super) fn comprehension(&mut self, f: &ForExpr, depth: usize) -> Res<Value> {
        let source = self.expr(&f.intro.collection_expr, depth)?;
        let Some(entries) = self.entries(source, depth)? else {
            return Ok(Value::Opaque("for expression"));
        };
        let mut list = Vec::new();
        let mut map = std::collections::BTreeMap::new();
        let outer = self.bindings.len();
        for pair in entries {
            self.bind(f.intro.key_var.as_ref(), f.intro.value_var.as_str(), pair)?;
            if let Some(cond) = &f.cond {
                let test = self.expr(&cond.expr, depth)?;
                if self.boolean(test) != Some(true) {
                    self.bindings.truncate(outer);
                    if self.boolean(test).is_none() {
                        return Ok(Value::Opaque("for expression filter"));
                    }
                    continue;
                }
            }
            let value = self.expr(&f.value_expr, depth)?;
            if let Some(expr) = &f.key_expr {
                let key = self.expr(expr, depth)?;
                let Some(name) = self.string(key) else {
                    self.bindings.truncate(outer);
                    return Ok(Value::Opaque("for expression key"));
                };
                let name = name.to_owned();
                self.charge(name.len())?;
                if f.grouping {
                    if !map.contains_key(&name) {
                        let group = self.push(Value::Sequence(vec![]), f.span().unwrap(), depth)?;
                        map.insert(name.clone(), (key, group));
                    }
                    let group = map[&name].1;
                    let Value::Sequence(items) = &mut self.nodes[group].value else {
                        unreachable!()
                    };
                    items.push(value);
                } else if map.insert(name, (key, value)).is_some() {
                    return Err((
                        self.nodes[key].start,
                        "duplicate HCL for expression key".into(),
                    ));
                }
            } else {
                list.push(value);
            }
            self.bindings.truncate(outer);
        }
        Ok(if f.key_expr.is_some() {
            Value::Mapping(map.into_values().collect())
        } else {
            Value::Sequence(list)
        })
    }

    pub(super) fn template(&mut self, template: &Template, depth: usize) -> Res<Value> {
        let mut output = Fragments::default();
        if let Some(reason) = self.render(template, depth, &mut output, (false, false))? {
            return Ok(Value::Opaque(reason));
        }
        Ok(output.finish())
    }

    fn render(
        &mut self,
        template: &Template,
        depth: usize,
        output: &mut Fragments,
        edges: (bool, bool),
    ) -> Res<Option<&'static str>> {
        if depth > MAX_DEPTH {
            return Err((self.at, "HCL template depth limit exceeded".into()));
        }
        for (index, element) in template.iter().enumerate() {
            self.charge(1)?;
            match element {
                Element::Literal(text) => {
                    // Strip only adjacent source whitespace, never the value
                    // produced by another interpolation or loop iteration.
                    let mut text = text.value().as_str();
                    self.charge(text.len())?;
                    if index
                        .checked_sub(1)
                        .and_then(|i| template.get(i))
                        .map_or(edges.0, |e| strips(e).1)
                    {
                        text = text.trim_start();
                    }
                    if template.get(index + 1).map_or(edges.1, |e| strips(e).0) {
                        text = text.trim_end();
                    }
                    output.text.push_str(text);
                }
                Element::Interpolation(i) => {
                    let value = self.expr(&i.expr, depth)?;
                    let cost = match self.data(value) {
                        Value::Scalar(text, _) => text.len(),
                        Value::Partial(s) => s.parts.iter().map(|s| s.len() + 24).sum(),
                        _ => 24,
                    };
                    self.charge(cost)?;
                    match self.data(value) {
                        Value::Scalar(_, Type::Null) => return Ok(Some("null interpolation")),
                        Value::Scalar(s, _) => output.text.push_str(s),
                        Value::Partial(s) => {
                            output.text.push_str(&s.parts[0]);
                            for part in &s.parts[1..] {
                                output.hole();
                                output.text.push_str(part);
                            }
                        }
                        _ => output.hole(),
                    }
                }
                Element::Directive(d) => match &**d {
                    Directive::If(d) => {
                        let test = self.expr(&d.if_expr.cond_expr, depth)?;
                        let (branch, trim) = match self.boolean(test) {
                            Some(true) => (
                                &d.if_expr.template,
                                (
                                    d.if_expr.strip.strip_end(),
                                    d.else_expr
                                        .as_ref()
                                        .map_or(d.endif_expr.strip, |e| e.strip)
                                        .strip_start(),
                                ),
                            ),
                            Some(false) => {
                                let Some(other) = &d.else_expr else { continue };
                                (
                                    &other.template,
                                    (other.strip.strip_end(), d.endif_expr.strip.strip_start()),
                                )
                            }
                            None => {
                                output.hole();
                                continue;
                            }
                        };
                        if let Some(reason) = self.render(branch, depth + 1, output, trim)? {
                            return Ok(Some(reason));
                        }
                    }
                    Directive::For(d) => {
                        let f = &d.for_expr;
                        let trim = (f.strip.strip_end(), d.endfor_expr.strip.strip_start());
                        let source = self.expr(&f.collection_expr, depth)?;
                        let Some(entries) = self.entries(source, depth)? else {
                            output.hole();
                            continue;
                        };
                        let outer = self.bindings.len();
                        for pair in entries {
                            self.bind(f.key_var.as_ref(), f.value_var.as_str(), pair)?;
                            let reason = self.render(&f.template, depth + 1, output, trim)?;
                            self.bindings.truncate(outer);
                            if reason.is_some() {
                                return Ok(reason);
                            }
                        }
                    }
                },
            }
        }
        Ok(None)
    }

    pub(super) fn call(&mut self, call: &FuncCall, depth: usize) -> Res<usize> {
        let span = call.span().expect("call span");
        let name = call.name.name.as_str();
        if call.name.is_namespaced()
            || call.args.expand_final()
            || !matches!(
                name,
                "jsonencode"
                    | "length"
                    | "concat"
                    | "merge"
                    | "keys"
                    | "values"
                    | "lookup"
                    | "join"
                    | "split"
                    | "lower"
                    | "upper"
                    | "trimspace"
                    | "tostring"
                    | "contains"
                    | "startswith"
                    | "endswith"
                    | "strcontains"
                    | "trimprefix"
                    | "trimsuffix"
                    | "flatten"
                    | "distinct"
                    | "reverse"
                    | "sort"
                    | "compact"
            )
        {
            return self.push(Value::Opaque("function call"), span, depth);
        }
        let mut args = Vec::new();
        for arg in call.args.iter() {
            args.push(self.expr(arg, depth + 1)?);
        }
        for &id in &args {
            self.charge(self.string(id).map_or(0, str::len))?;
        }
        let unknown = Value::Opaque("function call");
        let value = match (name, args.as_slice()) {
            ("jsonencode", [id]) => {
                // Copy only the container. Never turn a referenced local
                // itself into an encoded value.
                let projection = match self.data(*id) {
                    Value::Mapping(pairs) => Value::Mapping(pairs.clone()),
                    Value::Sequence(items) => Value::Sequence(items.clone()),
                    Value::Opaque("object with a computed key") => return Ok(*id),
                    _ => return self.push(unknown, span, depth),
                };
                let source = &self.nodes[*id];
                let id = self.push(projection, source.start..source.end, depth)?;
                self.encoded.insert(id);
                return Ok(id);
            }
            ("lookup", [map, key] | [map, key, _])
                if matches!(self.data(*map), Value::Mapping(_)) =>
            {
                if let Some(name) = self.string(*key).map(str::to_owned)
                    && let Some(item) = self.field(*map, &name)?.or_else(|| args.get(2).copied())
                {
                    return Ok(item);
                }
                unknown
            }
            ("merge", maps) => {
                let mut result = std::collections::BTreeMap::new();
                for &map in maps {
                    let Value::Mapping(pairs) = self.data(map) else {
                        return self.push(unknown, span, depth);
                    };
                    let cost = pairs.len() * 16;
                    self.charge(cost)?;
                    for &(key, id) in pairs {
                        result.insert(self.string(key).expect("string key"), (key, id));
                    }
                }
                Value::Mapping(result.into_values().collect())
            }
            ("keys" | "values", [map]) if matches!(self.data(*map), Value::Mapping(_)) => {
                let pairs = self.entries(*map, depth)?.unwrap();
                Value::Sequence(
                    pairs
                        .into_iter()
                        .map(|(k, v)| if name == "keys" { k } else { v })
                        .collect(),
                )
            }
            ("length", [id]) => match self.data(*id) {
                Value::Sequence(items) => number(items.len() as i64),
                Value::Mapping(pairs) => number(pairs.len() as i64),
                // Terraform counts grapheme clusters. ASCII without CRLF
                // has exactly one cluster per byte.
                Value::Scalar(s, Type::String | Type::HclString)
                    if s.is_ascii() && !s.contains("\r\n") =>
                {
                    number(s.len() as i64)
                }
                _ => unknown,
            },
            ("concat", lists) if lists.len() >= 2 => {
                let mut result = vec![];
                for &list in lists {
                    let Value::Sequence(items) = self.data(list) else {
                        return self.push(unknown, span, depth);
                    };
                    self.charge(items.len() * 8)?;
                    result.extend_from_slice(items);
                }
                Value::Sequence(result)
            }
            ("flatten", [list]) if matches!(self.data(*list), Value::Sequence(_)) => {
                let mut result = vec![];
                let mut pending = vec![*list];
                while let Some(item) = pending.pop() {
                    match self.data(item) {
                        Value::Sequence(items) => {
                            self.charge(items.len() * 8)?;
                            pending.extend(items.iter().rev());
                        }
                        Value::Opaque(_) => return self.push(unknown, span, depth),
                        _ => result.push(item),
                    }
                }
                Value::Sequence(result)
            }
            ("reverse" | "distinct" | "compact" | "sort", [list]) => {
                let Value::Sequence(items) = self.data(*list) else {
                    return self.push(unknown, span, depth);
                };
                let mut items = items.clone();
                self.charge(items.len() * 8)?;
                if name == "reverse" {
                    items.reverse();
                } else {
                    if name == "compact" {
                        items.retain(|&i| !matches!(self.data(i), Value::Scalar(_, Type::Null)));
                    }
                    for &id in &items {
                        let Some(text) = self.string(id) else {
                            return self.push(unknown, span, depth);
                        };
                        self.charge(text.len())?;
                    }
                    match name {
                        "sort" => items.sort_by_key(|&i| self.string(i)),
                        "compact" => items.retain(|&i| self.string(i) != Some("")),
                        _ => {
                            let mut seen = std::collections::HashSet::new();
                            items.retain(|&i| seen.insert(self.string(i)));
                        }
                    }
                }
                Value::Sequence(items)
            }
            ("contains", [list, target]) => {
                let Value::Sequence(items) = self.data(*list) else {
                    return self.push(unknown, span, depth);
                };
                let mut found = Some(false);
                let count = items.len();
                for &item in items {
                    self.charge(self.string(item).map_or(0, str::len))?;
                    match self.equal(item, *target) {
                        Some(true) => {
                            found = Some(true);
                            break;
                        }
                        None => found = None,
                        _ => {}
                    }
                }
                self.charge(count)?;
                found.map(boolean).unwrap_or(unknown)
            }
            ("join", [sep, lists @ ..]) if !lists.is_empty() => {
                let Some(sep) = self.string(*sep).map(str::to_owned) else {
                    return self.push(unknown, span, depth);
                };
                let mut result = String::new();
                let mut first = true;
                for &list in lists {
                    let Value::Sequence(items) = self.data(list) else {
                        return self.push(unknown, span, depth);
                    };
                    self.charge(items.len() * 8)?;
                    for &item in items {
                        let Some(text) = self.string(item) else {
                            return self.push(unknown, span, depth);
                        };
                        self.charge(text.len() + if first { 0 } else { sep.len() })?;
                        if !first {
                            result.push_str(&sep);
                        }
                        first = false;
                        result.push_str(text);
                    }
                }
                string(result)
            }
            ("split", [sep, text]) => {
                let (Some(sep), Some(text)) = (self.string(*sep), self.string(*text)) else {
                    return self.push(unknown, span, depth);
                };
                if sep.is_empty() {
                    return self.push(unknown, span, depth);
                }
                let (sep, text) = (sep.to_owned(), text.to_owned());
                let mut result = Vec::new();
                for part in text.split(&sep) {
                    result.push(self.push(string(part.to_owned()), span.clone(), depth + 1)?);
                }
                Value::Sequence(result)
            }
            ("tostring", [id]) => match self.data(*id) {
                Value::Scalar(_, Type::Null) | Value::Partial(_) => return Ok(*id),
                Value::Scalar(text, _) => string(text.clone()),
                _ => unknown,
            },
            (_, [id]) => match (name, self.string(*id)) {
                ("upper", Some(s)) if s.is_ascii() => string(s.to_ascii_uppercase()),
                ("lower", Some(s)) if s.is_ascii() => string(s.to_ascii_lowercase()),
                ("trimspace", Some(s)) => string(s.trim().into()),
                _ => unknown,
            },
            (_, [a, b]) => match (name, self.string(*a), self.string(*b)) {
                ("startswith", Some(s), Some(p)) => boolean(s.starts_with(p)),
                ("endswith", Some(s), Some(p)) => boolean(s.ends_with(p)),
                ("strcontains", Some(s), Some(p)) => boolean(s.contains(p)),
                ("trimprefix", Some(s), Some(p)) => string(s.strip_prefix(p).unwrap_or(s).into()),
                ("trimsuffix", Some(s), Some(p)) => string(s.strip_suffix(p).unwrap_or(s).into()),
                _ => unknown,
            },
            _ => unknown,
        };
        self.push(value, span, depth)
    }
}

fn strips(element: &Element) -> (bool, bool) {
    match element {
        Element::Literal(_) => (false, false),
        Element::Interpolation(i) => (i.strip.strip_start(), i.strip.strip_end()),
        Element::Directive(d) => match &**d {
            Directive::If(d) => (
                d.if_expr.strip.strip_start(),
                d.endif_expr.strip.strip_end(),
            ),
            Directive::For(d) => (
                d.for_expr.strip.strip_start(),
                d.endfor_expr.strip.strip_end(),
            ),
        },
    }
}

#[derive(Default)]
struct Fragments {
    parts: Vec<String>,
    text: String,
}

impl Fragments {
    fn hole(&mut self) {
        self.parts.push(std::mem::take(&mut self.text));
    }

    fn finish(mut self) -> Value {
        if self.parts.is_empty() {
            return string(self.text);
        }
        self.parts.push(self.text);
        if self.parts.iter().all(String::is_empty) {
            Value::Opaque("interpolated template")
        } else {
            Value::Partial(PartialString { parts: self.parts })
        }
    }
}
