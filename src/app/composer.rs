use super::*;

impl App {
    // ---- commit -------------------------------------------------------

    /// The Commit split-button's three choices, in menu order.
    pub const COMMIT_MENU_ITEMS: [&'static str; 3] = ["Commit", "Amend", "Commit and Push"];

    /// Open the Commit split-button menu (chevron click, or `C` in the
    /// changes list).
    pub fn open_commit_menu(&mut self) {
        self.set_overlay(Overlay::CommitMenu { selected: 0 });
    }

    pub(super) fn handle_commit_menu_key(&mut self, key: KeyEvent) -> bool {
        let Some(Overlay::CommitMenu { selected }) = self.overlay.take() else {
            return false;
        };
        let last = Self::COMMIT_MENU_ITEMS.len() - 1;
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                let selected = (selected + 1).min(last);
                self.set_overlay(Overlay::CommitMenu { selected });
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let selected = selected.saturating_sub(1);
                self.set_overlay(Overlay::CommitMenu { selected });
            }
            KeyCode::Enter => self.run_commit_menu_item(selected),
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('C') => {}
            _ => self.set_overlay(Overlay::CommitMenu { selected }),
        }
        true
    }

    pub(super) fn run_commit_menu_item(&mut self, selected: usize) {
        self.overlay = None;
        match selected {
            1 => self.open_composer(true),
            2 => {
                self.push_after_commit = true;
                self.open_composer(false);
                if !matches!(self.overlay, Some(Overlay::Composer(_))) {
                    // Nothing staged: the composer refused, so the push
                    // promise must not outlive the attempt.
                    self.push_after_commit = false;
                }
            }
            _ => self.open_composer(false),
        }
    }

    pub fn open_composer(&mut self, amend: bool) {
        self.notice = None;
        if amend {
            match self.repo.last_commit_message() {
                Ok(message) => {
                    let composer = Composer::from_message(&message, true);
                    self.set_overlay(Overlay::Composer(composer));
                }
                Err(err) => self.notice = Some(format!("could not read the last message: {err}")),
            }
            return;
        }
        let composer = self.composer_draft.take().unwrap_or_else(Composer::new);
        if self.counts.staged == 0 && !composer.amend {
            self.notice = Some("nothing staged yet — draft kept; stage a change first".to_owned());
        }
        self.set_overlay(Overlay::Composer(composer));
    }

    /// The live composer when open, otherwise the draft parked by a cancel or
    /// place switch. Used by session save; amend drafts are never parked.
    pub(super) fn composer_snapshot(&self) -> Option<Composer> {
        match &self.overlay {
            Some(Overlay::Composer(composer)) if !composer.amend => Some(composer.clone()),
            _ => self.composer_draft.clone(),
        }
    }

    /// Park the open normal-composer text before its overlay is replaced.
    pub(super) fn remember_composer_draft(&mut self) {
        if let Some(Overlay::Composer(composer)) = self.overlay.as_ref()
            && !composer.amend
        {
            self.composer_draft = Some(composer.clone());
        }
    }

    pub(super) fn submit_composer(&mut self) {
        let Some(Overlay::Composer(composer)) = self.overlay.as_ref() else {
            return;
        };
        if composer.is_empty() {
            self.notice = Some("a commit needs a subject".to_owned());
            return;
        }
        if !composer.amend && self.counts.staged == 0 {
            self.notice =
                Some("nothing staged — draft kept; stage a change first".to_owned());
            self.push_after_commit = false;
            return;
        }
        let op = Op::Commit {
            message: composer.message(),
            amend: composer.amend,
            signoff: composer.signoff,
        };
        // Keep the draft until the commit actually lands: a pre-commit hook or a
        // rejected message must not cost the user their typing.
        self.retry_composer = match self.overlay.take() {
            Some(Overlay::Composer(composer)) => Some(composer),
            other => {
                self.overlay = other;
                None
            }
        };
        self.submit(op);
    }

    pub fn request_undo_commit(&mut self) {
        match self.repo.head_exists() {
            Ok(true) => {}
            Ok(false) => {
                self.notice = Some("there is no commit to undo".to_owned());
                return;
            }
            Err(err) => {
                self.notice = Some(format!("could not read HEAD: {err}"));
                return;
            }
        }
        let pending = Pending::UndoCommit;
        self.set_overlay(Overlay::Confirm(Confirm::YesNo {
            hint: "undo the last commit (keeps it staged)? y yes · n no".to_owned(),
            pending,
        }));
    }
}
