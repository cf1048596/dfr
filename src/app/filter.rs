use super::App;
use crate::github::PrSummary;

// which PR authors the select page shows: "alice bob -dependabot" shows alice's and
// bob's, never dependabot's. names match ignoring case, and any part of a login will
// do, so "dependabot" catches "dependabot[bot]"
#[derive(Default, Clone, PartialEq, Debug)]
pub struct AuthorFilter {
    pub only: Vec<String>, // none means everyone
    pub hide: Vec<String>,
}

impl AuthorFilter {
    pub fn parse(text: &str) -> Self {
        let mut filter = AuthorFilter::default();
        for word in text.split(|c: char| c.is_whitespace() || c == ',') {
            let word = word.trim_start_matches('@');
            if let Some(name) = word.strip_prefix(['-', '!']) {
                filter.hide_author(name.trim_start_matches('@'));
            } else if !word.is_empty() && !filter.only.iter().any(|w| w.eq_ignore_ascii_case(word))
            {
                filter.only.push(word.to_string());
            }
        }
        filter
    }

    pub fn is_empty(&self) -> bool {
        self.only.is_empty() && self.hide.is_empty()
    }

    pub fn matches(&self, author: &str) -> bool {
        let author = author.to_lowercase();
        let hit = |word: &String| author.contains(&word.to_lowercase());
        (self.only.is_empty() || self.only.iter().any(hit)) && !self.hide.iter().any(hit)
    }

    pub fn hide_author(&mut self, name: &str) {
        if name.is_empty() {
            return;
        }
        self.only.retain(|w| !w.eq_ignore_ascii_case(name));
        if !self.hide.iter().any(|w| w.eq_ignore_ascii_case(name)) {
            self.hide.push(name.to_string());
        }
    }

    // just this one author, as `a` sets it
    pub fn is_only(&self, name: &str) -> bool {
        self.hide.is_empty() && self.only.len() == 1 && self.only[0].eq_ignore_ascii_case(name)
    }
}

// written back the way it's typed, for the header and to edit again
impl std::fmt::Display for AuthorFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let words: Vec<String> = self
            .only
            .iter()
            .cloned()
            .chain(self.hide.iter().map(|w| format!("-{w}")))
            .collect();
        write!(f, "{}", words.join(" "))
    }
}

impl App {
    pub fn selected_pr(&self) -> Option<&PrSummary> {
        self.shown.get(self.select_cursor).map(|&i| &self.prs[i])
    }

    // work out which PRs show, keeping the cursor on `keep` if it still does
    pub(super) fn refilter(&mut self, keep: Option<u64>) {
        let filter = &self.author_filter;
        self.shown = (0..self.prs.len())
            .filter(|&i| filter.matches(&self.prs[i].author))
            .collect();
        let kept = keep.and_then(|number| {
            self.shown
                .iter()
                .position(|&i| self.prs[i].number == number)
        });
        self.select_cursor = kept
            .unwrap_or(self.select_cursor)
            .min(self.shown.len().saturating_sub(1));
    }

    pub(super) fn set_author_filter(&mut self, filter: AuthorFilter) {
        let keep = self.selected_pr().map(|pr| pr.number);
        self.author_filter = filter;
        self.refilter(keep);
    }

    // `a`: just the PRs by whoever opened this one, or everyone's again
    pub(super) fn only_cursor_author(&mut self) {
        let Some(author) = self.selected_pr().map(|pr| pr.author.clone()) else {
            return;
        };
        if self.author_filter.is_only(&author) {
            self.set_author_filter(AuthorFilter::default());
        } else {
            self.set_author_filter(AuthorFilter {
                only: vec![author],
                hide: Vec::new(),
            });
        }
    }

    // `x`: none of the PRs by whoever opened this one
    pub(super) fn hide_cursor_author(&mut self) {
        let Some(author) = self.selected_pr().map(|pr| pr.author.clone()) else {
            return;
        };
        let mut filter = self.author_filter.clone();
        filter.hide_author(&author);
        self.set_author_filter(filter);
        self.status = format!("hiding {author}'s PRs · esc shows everyone again");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_shows_everyone() {
        let filter = AuthorFilter::parse("  ");
        assert!(filter.is_empty());
        assert!(filter.matches("anyone"));
    }

    #[test]
    fn only_and_hide() {
        let filter = AuthorFilter::parse("alice, @Bob -dependabot !renovate");
        assert_eq!(filter.only, ["alice", "Bob"]);
        assert_eq!(filter.hide, ["dependabot", "renovate"]);
        assert!(filter.matches("alice"));
        assert!(filter.matches("bob"));
        assert!(!filter.matches("carol"));
        assert_eq!(filter.to_string(), "alice Bob -dependabot -renovate");
    }

    #[test]
    fn hide_alone_keeps_the_rest() {
        let filter = AuthorFilter::parse("-dependabot");
        assert!(!filter.matches("dependabot[bot]"));
        assert!(!filter.matches("app/Dependabot"));
        assert!(filter.matches("alice"));
    }

    #[test]
    fn hiding_an_author_drops_them_from_only() {
        let mut filter = AuthorFilter::parse("alice bob");
        filter.hide_author("Alice");
        assert_eq!(filter.to_string(), "bob -Alice");
        filter.hide_author("alice");
        assert_eq!(filter.hide.len(), 1);
        assert!(AuthorFilter::parse("bob").is_only("BOB"));
    }
}
