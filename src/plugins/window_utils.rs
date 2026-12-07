use anyhow::{Context, Result};
use regex::Regex;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex as StdMutex};

/// Execute a shell command in the background without waiting for completion.
#[allow(dead_code)]
pub fn execute_command(command: &str) -> Result<()> {
    Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("failed to execute command: {}", command))?;
    Ok(())
}

/// Window matcher: regex patterns for app_id and/or title.
#[derive(Debug, Clone)]
pub struct WindowMatcher<'a> {
    pub app_id: Option<&'a [String]>,
    pub title: Option<&'a [String]>,
}

impl<'a> WindowMatcher<'a> {
    pub fn new(app_id: Option<&'a [String]>, title: Option<&'a [String]>) -> Self {
        Self { app_id, title }
    }
}

/// Window matcher with a regex compilation cache.
pub struct WindowMatcherCache {
    regex_cache: Arc<StdMutex<HashMap<String, Arc<Regex>>>>,
}

impl WindowMatcherCache {
    pub fn new() -> Self {
        Self {
            regex_cache: Arc::new(StdMutex::new(HashMap::new())),
        }
    }

    fn get_regex(&self, pattern: &str) -> Result<Arc<Regex>> {
        {
            let cache = self.regex_cache.lock().unwrap();
            if let Some(regex) = cache.get(pattern) {
                return Ok(Arc::clone(regex));
            }
        }
        // Case-insensitive to handle app_id/title case variations.
        let regex = Arc::new(
            regex::RegexBuilder::new(pattern)
                .case_insensitive(true)
                .build()
                .with_context(|| format!("failed to compile regex pattern: {}", pattern))?,
        );
        let mut cache = self.regex_cache.lock().unwrap();
        if let Some(existing) = cache.get(pattern) {
            return Ok(Arc::clone(existing));
        }
        cache.insert(pattern.to_string(), Arc::clone(&regex));
        Ok(regex)
    }

    /// Matching semantics (same as piri):
    /// - any app_id pattern matches → true
    /// - any title pattern matches → true
    /// - both specified → OR logic
    /// - neither matches → false
    pub fn matches(
        &self,
        window_app_id: Option<&String>,
        window_title: Option<&String>,
        matcher: &WindowMatcher<'_>,
    ) -> Result<bool> {
        if let Some(app_id_patterns) = matcher.app_id {
            if let Some(window_app_id) = window_app_id {
                for pattern in app_id_patterns {
                    let regex = self.get_regex(pattern)?;
                    if regex.is_match(window_app_id) {
                        return Ok(true);
                    }
                }
            }
        }

        if let Some(title_patterns) = matcher.title {
            if let Some(window_title) = window_title {
                for pattern in title_patterns {
                    let regex = self.get_regex(pattern)?;
                    if regex.is_match(window_title) {
                        return Ok(true);
                    }
                }
            }
        }

        Ok(false)
    }

    pub fn clear_cache(&self) {
        self.regex_cache.lock().unwrap().clear();
    }
}

impl Default for WindowMatcherCache {
    fn default() -> Self {
        Self::new()
    }
}
