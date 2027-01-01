//! The search engine for words typed into the address bar or a new tab
//! page. DuckDuckGo unless the person picks another one or their own, the
//! way Ladybird lets people choose and add search engines.

use serde::Serialize;
use url::Url;

/// A search engine to choose from.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Engine {
    pub id: &'static str,
    pub name: &'static str,
    /// The search address, with `%s` where the words go.
    pub template: &'static str,
}

/// The engines in Settings, all of which say they do not profile you.
pub const ENGINES: &[Engine] = &[
    Engine {
        id: "duckduckgo",
        name: "DuckDuckGo",
        template: "https://duckduckgo.com/?q=%s",
    },
    Engine {
        id: "startpage",
        name: "Startpage",
        template: "https://www.startpage.com/sp/search?query=%s",
    },
    Engine {
        id: "brave",
        name: "Brave Search",
        template: "https://search.brave.com/search?q=%s",
    },
    Engine {
        id: "mojeek",
        name: "Mojeek",
        template: "https://www.mojeek.com/search?q=%s",
    },
];

pub const DEFAULT: &str = "duckduckgo";

/// The setting's value for the person's own engine.
pub const CUSTOM: &str = "custom";

/// The template for a choice: one of the engines, or the person's own.
/// Anything unknown falls back to DuckDuckGo.
pub fn template(choice: &str, custom: Option<&str>) -> String {
    if choice == CUSTOM {
        if let Some(t) = custom.and_then(|t| check_template(t).ok()) {
            return t;
        }
    }
    engine(choice).template.to_string()
}

/// The name to show for a choice, for example in the new tab page's box.
pub fn name(choice: &str, custom: Option<&str>) -> &'static str {
    if choice == CUSTOM && custom.is_some_and(|t| check_template(t).is_ok()) {
        return "your search engine";
    }
    engine(choice).name
}

/// The engine for an id, DuckDuckGo when there is none.
pub fn engine(id: &str) -> &'static Engine {
    ENGINES.iter().find(|e| e.id == id).unwrap_or(&ENGINES[0])
}

/// Checks a search address typed by hand. It must be a web address with
/// `%s` once where the words go, and no `#` part (the private new tab page
/// is a data: page, where a `#` would cut it short).
pub fn check_template(text: &str) -> Result<String, String> {
    let t = text.trim();
    if t.matches("%s").count() != 1 {
        return Err("put %s once where the search words go".into());
    }
    let u = Url::parse(&t.replace("%s", "test"))
        .map_err(|_| "that is not a web address".to_string())?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return Err("use an http or https address".into());
    }
    if t.contains('#') {
        return Err("leave out the part after #".into());
    }
    Ok(t.to_string())
}

/// The address that searches for `words` with `template`. Spaces become
/// %20 rather than +, which also works where %s sits in the path, and
/// matches what the new tab page does.
pub fn url_for(template: &str, words: &str) -> Url {
    let mut q = String::with_capacity(words.len() * 3);
    for b in words.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            q.push(b as char);
        } else {
            q.push_str(&format!("%{b:02X}"));
        }
    }
    Url::parse(&template.replacen("%s", &q, 1))
        .or_else(|_| Url::parse(&ENGINES[0].template.replacen("%s", &q, 1)))
        .expect("the default search address is valid")
}

/// What the private new tab page's search form needs: where it sends the
/// words, under which name, the other fixed values, and the engine's name.
/// That page has no script, so the template must fit a plain form, with
/// `%s` as one value in the query. Other templates use DuckDuckGo there.
pub struct Form {
    pub action: String,
    pub field: String,
    pub hidden: Vec<(String, String)>,
    pub name: String,
}

pub fn form(template: &str, name: &str) -> Form {
    let fits = Url::parse(&template.replace("%s", "OSPREYWORDS"))
        .ok()
        .and_then(|u| {
            let pairs: Vec<(String, String)> = u.query_pairs().into_owned().collect();
            let field = pairs.iter().find(|(_, v)| v == "OSPREYWORDS")?.0.clone();
            let hidden = pairs.into_iter().filter(|(k, _)| *k != field).collect();
            let mut action = u.clone();
            action.set_query(None);
            Some(Form {
                action: action.to_string(),
                field,
                hidden,
                name: name.to_string(),
            })
        });
    fits.unwrap_or_else(|| Form {
        action: "https://duckduckgo.com/".into(),
        field: "q".into(),
        hidden: Vec::new(),
        name: "DuckDuckGo".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_engine_makes_a_search_address() {
        for e in ENGINES {
            let u = url_for(e.template, "merge ts & mp4");
            assert_eq!(u.scheme(), "https", "{}", e.id);
            assert!(u.as_str().contains("merge%20ts%20%26%20mp4"), "{u}");
            assert!(check_template(e.template).is_ok(), "{}", e.id);
        }
    }

    #[test]
    fn own_templates_are_checked() {
        assert!(check_template("https://search.example/find/%s").is_ok());
        assert!(
            check_template("https://search.example/?q=").is_err(),
            "no %s"
        );
        assert!(
            check_template("https://a.example/?q=%s&b=%s").is_err(),
            "twice"
        );
        assert!(check_template("javascript:alert(%s)").is_err());
        assert!(check_template("file:///etc/%s").is_err());
        assert!(check_template("https://a.example/?q=%s#top").is_err());
        assert_eq!(
            template(CUSTOM, Some("ftp://x/%s")),
            ENGINES[0].template,
            "a bad own one falls back"
        );
        assert_eq!(template("nonsense", None), ENGINES[0].template);
        assert_eq!(
            template(CUSTOM, Some(" https://s.example/?q=%s ")),
            "https://s.example/?q=%s"
        );
    }

    #[test]
    fn the_private_page_form_follows_the_engine() {
        let f = form(engine("startpage").template, "Startpage");
        assert_eq!(f.action, "https://www.startpage.com/sp/search");
        assert_eq!(f.field, "query");
        let f = form("https://s.example/search?lang=en&q=%s", "Mine");
        assert_eq!((f.field.as_str(), f.hidden.len()), ("q", 1));
        assert_eq!(f.hidden[0], ("lang".to_string(), "en".to_string()));
        // %s in the path cannot be a plain form, so DuckDuckGo stands in.
        let f = form("https://s.example/find/%s", "Mine");
        assert_eq!(
            (f.action.as_str(), f.name.as_str()),
            ("https://duckduckgo.com/", "DuckDuckGo")
        );
    }
}
