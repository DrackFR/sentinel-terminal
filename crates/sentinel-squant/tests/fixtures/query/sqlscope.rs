//! Minimal structural view of generated SQL for tests: parenthesised scopes, each with its
//! own text (nested groups replaced by `(…)`), its parent and the CTE it defines, if any.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

/// One parenthesised group of the SQL text (index 0 is the whole statement).
#[derive(Debug, Clone)]
pub struct Scope {
    pub start: usize,
    pub end: usize,
    pub parent: Option<usize>,
    /// Text of the group with nested groups replaced by `(…)`.
    pub own: String,
    /// CTE name when the group is a `name AS ( … )` body.
    pub cte: Option<String>,
}

impl Scope {
    /// Whether the group is a SELECT scope (CTE body, subquery, derived table).
    pub fn is_select(&self) -> bool {
        self.own.trim_start().starts_with("SELECT")
    }
}

/// Splits `sql` into scopes. Single-quoted literals are skipped (they never contain parens
/// that matter here, but quotes may contain `(`).
pub fn scopes(sql: &str) -> Vec<Scope> {
    let bytes = sql.as_bytes();
    let mut out = vec![Scope {
        start: 0,
        end: sql.len(),
        parent: None,
        own: String::new(),
        cte: None,
    }];
    let mut stack = vec![0usize];
    let mut in_quote = false;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'\'' => in_quote = !in_quote,
            b'(' if !in_quote => {
                let before = sql[..i].trim_end();
                let cte = before
                    .strip_suffix(" AS")
                    .and_then(|x| {
                        x.rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                            .next()
                    })
                    .filter(|n| !n.is_empty() && stack.len() == 1)
                    .map(str::to_owned);
                out.push(Scope {
                    start: i + 1,
                    end: i + 1,
                    parent: stack.last().copied(),
                    own: String::new(),
                    cte,
                });
                stack.push(out.len() - 1);
            }
            b')' if !in_quote => {
                let id = stack.pop().unwrap();
                out[id].end = i;
            }
            _ => {}
        }
    }
    assert_eq!(stack, vec![0], "unbalanced parentheses in generated SQL");
    // Own text: copy the group's bytes, skipping nested groups.
    for id in 0..out.len() {
        let (s, e) = (out[id].start, out[id].end);
        let children: Vec<(usize, usize)> = out
            .iter()
            .filter(|c| c.parent == Some(id))
            .map(|c| (c.start, c.end))
            .collect();
        let mut own = String::new();
        let mut pos = s;
        for (cs, ce) in children {
            own.push_str(&sql[pos..cs - 1]);
            own.push_str("(…)");
            pos = ce + 1;
        }
        own.push_str(&sql[pos..e]);
        out[id].own = own;
    }
    out
}

/// Whether scope `id` lies inside the body of a CTE named in `names`.
pub fn inside_cte(all: &[Scope], mut id: usize, names: &[&str]) -> bool {
    loop {
        if let Some(n) = &all[id].cte {
            if names.contains(&n.as_str()) {
                return true;
            }
        }
        match all[id].parent {
            Some(p) => id = p,
            None => return false,
        }
    }
}

/// Body text (full, not own) of the CTE named `name`.
pub fn cte_body<'a>(sql: &'a str, all: &[Scope], name: &str) -> Option<&'a str> {
    all.iter()
        .find(|s| s.cte.as_deref() == Some(name))
        .map(|s| &sql[s.start..s.end])
}

/// Expression aliased `AS <alias>` in a scope's own text (comma-delimited select list).
pub fn select_expr(own: &str, alias: &str) -> Option<String> {
    let needle = format!(" AS {alias}");
    let at = own
        .find(&format!("{needle},"))
        .or_else(|| own.find(&format!("{needle}\n")))?;
    let head = &own[..at];
    let start = head
        .rfind(", ")
        .map_or_else(|| head.find("SELECT ").map_or(0, |p| p + 7), |p| p + 2);
    Some(head[start..].trim().to_owned())
}
