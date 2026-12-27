//! Named conflict-resolution recipes, kept per repository.
//!
//! A recipe is the ordered list of choices for a file's conflict blocks. It is
//! stored under `.git/` so a clone never carries one repository's resolution
//! convention into another.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::Choice;
use crate::git::Repo;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeBook {
    #[serde(default)]
    pub recipes: Vec<Recipe>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipe {
    pub name: String,
    #[serde(default)]
    pub choices: Vec<Choice>,
}

impl Recipe {
    /// Compact description of the decisions, for the recipes overlay.
    pub fn summary(&self) -> String {
        let chosen = self
            .choices
            .iter()
            .map(|choice| choice.key().to_string())
            .collect::<Vec<_>>()
            .join(" ");
        if chosen.is_empty() {
            format!("{} blocks", self.choices.len())
        } else {
            format!("{} blocks · {}", self.choices.len(), chosen)
        }
    }
}

impl RecipeBook {
    pub fn load(repo: &Repo) -> Self {
        let path = path(repo);
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, repo: &Repo) -> Result<(), String> {
        let path = path(repo);
        let text =
            toml::to_string_pretty(self).map_err(|err| format!("cannot render recipes ({err})"))?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("cannot create {} ({err})", parent.display()))?;
        }
        let temporary = path.with_extension(format!("toml.tmp.{}", std::process::id()));
        std::fs::write(&temporary, text)
            .map_err(|err| format!("cannot write {} ({err})", temporary.display()))?;
        std::fs::rename(&temporary, &path)
            .map_err(|err| format!("cannot replace {} ({err})", path.display()))?;
        Ok(())
    }

    pub fn set(&mut self, name: &str, choices: Vec<Choice>) {
        if let Some(existing) = self.recipes.iter_mut().find(|recipe| recipe.name == name) {
            existing.choices = choices;
        } else {
            self.recipes.push(Recipe {
                name: name.to_owned(),
                choices,
            });
        }
        self.recipes
            .sort_by(|left, right| left.name.cmp(&right.name));
    }

    pub fn remove(&mut self, name: &str) {
        self.recipes.retain(|recipe| recipe.name != name);
    }
}

fn path(repo: &Repo) -> PathBuf {
    repo.git_dir().join("git-diff-recipes.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipes_round_trip_through_toml() {
        let mut book = RecipeBook::default();
        book.set("prefer incoming", vec![Choice::Theirs, Choice::Both]);
        let text = toml::to_string_pretty(&book).expect("render");
        let parsed: RecipeBook = toml::from_str(&text).expect("parse");
        assert_eq!(parsed, book);
        assert_eq!(parsed.recipes[0].name, "prefer incoming");
        assert_eq!(parsed.recipes[0].summary(), "2 blocks · t b");
    }
}
