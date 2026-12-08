//! Projects and the pages that belong to them (plan section 9, Projects). A project is
//! the name tasks and agents carry; the browser extension maps a page to one by URL
//! prefix.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use tasket_types::{Change, Event, NewProject, Project, ProjectPatch};

use crate::{CoreError, Result, Store, non_empty, now, record};

impl Store {
    pub fn projects(&self) -> Result<Vec<Project>> {
        let mut urls: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut stmt = self
            .conn
            .prepare("SELECT project, prefix FROM project_urls ORDER BY prefix")?;
        for row in stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))? {
            let (project, prefix): (String, String) = row?;
            urls.entry(project).or_default().push(prefix);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT name, created_at FROM projects ORDER BY name")?;
        let rows = stmt.query_map([], |row| {
            let name: String = row.get(0)?;
            Ok(Project {
                urls: urls.remove(&name).unwrap_or_default(),
                name,
                created_at: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The project a page belongs to: the one with the longest URL prefix of it.
    pub fn project_for_url(&self, url: &str) -> Result<Option<Project>> {
        covering(&self.conn, url)?
            .map(|(_, project)| get(&self.conn, &project))
            .transpose()
    }

    pub fn create_project(&mut self, req: &NewProject) -> Result<Project> {
        let name = non_empty(Some(&req.name))
            .ok_or_else(|| CoreError::Invalid("a project needs a name".into()))?;
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let added = tx.execute(
            "INSERT OR IGNORE INTO projects (name, created_at) VALUES (?1, ?2)",
            params![name, now()],
        )?;
        if added == 0 {
            return Err(CoreError::Conflict(format!("project {name} exists")));
        }
        let mut changed = set_urls(&tx, name, &req.urls)?;
        changed.insert(name.to_owned());
        record_all(&tx, &changed, &mut out)?;
        let project = get(&tx, name)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(project)
    }

    pub fn update_project(&mut self, name: &str, patch: &ProjectPatch) -> Result<Project> {
        let mut out = Vec::new();
        let tx = self.conn.transaction()?;
        let known = get(&tx, name)?;
        let mut urls = patch.urls.clone();
        if let Some(page) = &patch.page {
            let mut kept = urls.unwrap_or(known.urls);
            kept.push(page_prefix(&tx, page)?);
            urls = Some(kept);
        }
        if let Some(urls) = &urls {
            let mut changed = set_urls(&tx, name, urls)?;
            changed.insert(name.to_owned());
            record_all(&tx, &changed, &mut out)?;
        }
        let project = get(&tx, name)?;
        tx.commit()?;
        self.events.extend(out);
        Ok(project)
    }
}

/// Records a project a task or agent names, the first time one does.
pub(crate) fn note_in(tx: &Transaction, name: &str, out: &mut Vec<Event>) -> Result<()> {
    let added = tx.execute(
        "INSERT OR IGNORE INTO projects (name, created_at) VALUES (?1, ?2)",
        params![name, now()],
    )?;
    if added > 0 {
        record_all(tx, &BTreeSet::from([name.to_owned()]), out)?;
    }
    Ok(())
}

/// The longest prefix that covers the page, with its project.
fn covering(conn: &Connection, url: &str) -> Result<Option<(String, String)>> {
    let mut stmt = conn.prepare("SELECT prefix, project FROM project_urls")?;
    let url = lowercase_origin(url);
    let mut best: Option<(String, String)> = None;
    for row in stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))? {
        let (prefix, project): (String, String) = row?;
        let longer = best
            .as_ref()
            .is_none_or(|(known, _)| prefix.len() > known.len());
        if longer && covers(&prefix, &url) {
            best = Some((prefix, project));
        }
    }
    Ok(best)
}

/// The prefix that gives the page its project, or the page's origin when none does.
fn page_prefix(conn: &Connection, page: &str) -> Result<String> {
    let page = page.trim();
    if let Some((prefix, _)) = covering(conn, page)? {
        return Ok(prefix);
    }
    let origin = match page.split_once("://") {
        Some((scheme, rest)) => {
            let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
            // Without a `user:password@`, which is no part of the origin.
            let host = authority.rsplit('@').next().unwrap_or(authority);
            format!("{scheme}://{host}")
        }
        None => page.to_owned(),
    };
    url_prefix(&origin)
}

/// Gives the project these prefixes, and only these. Returns the other projects a
/// prefix moved away from.
fn set_urls(tx: &Transaction, name: &str, urls: &[String]) -> Result<BTreeSet<String>> {
    let prefixes = urls
        .iter()
        .map(|url| url_prefix(url))
        .collect::<Result<BTreeSet<_>>>()?;
    tx.execute("DELETE FROM project_urls WHERE project = ?1", [name])?;
    let mut moved_from = BTreeSet::new();
    for prefix in &prefixes {
        let previous: Option<String> = tx
            .query_row(
                "SELECT project FROM project_urls WHERE prefix = ?1",
                [prefix],
                |row| row.get(0),
            )
            .optional()?;
        moved_from.extend(previous);
        tx.execute(
            "INSERT INTO project_urls (prefix, project) VALUES (?1, ?2) \
             ON CONFLICT (prefix) DO UPDATE SET project = excluded.project",
            params![prefix, name],
        )?;
    }
    Ok(moved_from)
}

fn record_all(tx: &Transaction, names: &BTreeSet<String>, out: &mut Vec<Event>) -> Result<()> {
    for name in names {
        let project = get(tx, name)?;
        record(tx, Change::Project { project }, out)?;
    }
    Ok(())
}

fn get(conn: &Connection, name: &str) -> Result<Project> {
    let created_at = conn
        .query_row(
            "SELECT created_at FROM projects WHERE name = ?1",
            [name],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("project {name}")))?;
    let mut stmt =
        conn.prepare("SELECT prefix FROM project_urls WHERE project = ?1 ORDER BY prefix")?;
    let urls = stmt
        .query_map([name], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Project {
        name: name.to_owned(),
        urls,
        created_at,
    })
}

/// An origin with maybe a path, as `covers` compares it: lowercase scheme and host, no
/// slash at the end.
fn url_prefix(input: &str) -> Result<String> {
    let invalid = || {
        CoreError::Invalid(format!(
            "{input:?} is no URL prefix: give an http or https origin, maybe with a path"
        ))
    };
    let text = lowercase_origin(input.trim());
    let (scheme, rest) = text.split_once("://").ok_or_else(invalid)?;
    let host = rest.split('/').next().unwrap_or_default();
    if !matches!(scheme, "http" | "https")
        || host.is_empty()
        || rest.contains(['?', '#'])
        || rest.contains(char::is_whitespace)
    {
        return Err(invalid());
    }
    Ok(text.trim_end_matches('/').to_owned())
}

/// What tasks filed from one page share: its URL without query, fragment or a slash at
/// the end, with the scheme and host in lowercase. A fragment that is a hash router's
/// route (`#/orders`, `#!/orders`) stays: it names the page.
pub(crate) fn page_key(url: &str) -> String {
    let url = lowercase_origin(url.trim());
    let (url, route) = match url.split_once('#') {
        Some((url, fragment)) if fragment.starts_with('/') || fragment.starts_with("!/") => {
            (url, Some(fragment))
        }
        Some((url, _)) => (url, None),
        None => (url.as_str(), None),
    };
    let path = url
        .split('?')
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    let route = route.map(|route| {
        let route = route.split('?').next().unwrap_or_default();
        route.trim_end_matches('/')
    });
    match route {
        // `#/` and `#!/` are the router's root: the page itself.
        Some(route) if !matches!(route, "" | "!") => format!("{path}/#{route}"),
        _ => path.to_owned(),
    }
}

/// The URL with its scheme and host in lowercase, as browsers give them, so pages and
/// prefixes compare alike.
fn lowercase_origin(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, tail) = rest.split_at(end);
    format!(
        "{}://{}{tail}",
        scheme.to_ascii_lowercase(),
        host.to_ascii_lowercase()
    )
}

/// Whether the page is under the prefix, which ends where a path segment does.
fn covers(prefix: &str, url: &str) -> bool {
    url.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_are_origins_with_a_path() {
        assert_eq!(
            url_prefix(" HTTP://LocalHost:5173/ ").unwrap(),
            "http://localhost:5173"
        );
        assert_eq!(
            url_prefix("https://example.org/Shop/").unwrap(),
            "https://example.org/Shop"
        );
        for bad in [
            "localhost:5173",
            "ftp://x",
            "http://",
            "http://a/?q",
            "http://a b",
        ] {
            assert!(url_prefix(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_prefix_covers_its_pages_only() {
        let prefix = "http://localhost:5173";
        assert!(covers(prefix, "http://localhost:5173"));
        assert!(covers(prefix, "http://localhost:5173/orders?id=1"));
        assert!(!covers(prefix, "http://localhost:51730/"));
        assert!(covers(
            "https://example.org/shop",
            "https://example.org/shop#top"
        ));
        assert!(!covers(
            "https://example.org/shop",
            "https://example.org/shopping"
        ));
        assert_eq!(
            lowercase_origin("HTTP://LocalHost:5173/Orders?Q=1"),
            "http://localhost:5173/Orders?Q=1"
        );
        assert_eq!(
            page_key("HTTP://LocalHost:5173/Orders/?id=1#top"),
            "http://localhost:5173/Orders"
        );
        assert_eq!(
            page_key("http://localhost:4200/?v=2#/users/?tab=1"),
            "http://localhost:4200/#/users"
        );
        assert_eq!(
            page_key("http://localhost:4200#!/users"),
            "http://localhost:4200/#!/users"
        );
        assert_eq!(
            page_key("http://localhost:4200/#!/"),
            "http://localhost:4200"
        );
        assert_ne!(
            page_key("http://localhost:4200/#/orders"),
            page_key("http://localhost:4200/#/users")
        );
    }
}
