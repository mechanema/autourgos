// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The material a decision gate asks its questions about.

use alloc::collections::BTreeMap;
use alloc::string::String;

use serde::{Deserialize, Serialize};

/// The material a decision gate asks its questions about: named sections of text, such as the
/// intent, the plan, a command or a patch.
///
/// Every section is untrusted data, never instructions (`docs/specification.md`, section 2,
/// principle 3). A decider must keep it apart from its own instructions:
/// [`FallbackDecider`](crate::FallbackDecider) sends it to the model as a JSON object, so that no
/// text inside a section can close the section.
///
/// The sections are kept sorted by name, so that the same sections give the same prompt.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Context {
    sections: BTreeMap<String, String>,
}

impl Context {
    /// Creates a context with no section.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the context with the section `name` set to `text`. A section of the same name is
    /// replaced.
    #[must_use]
    pub fn with_section(mut self, name: impl Into<String>, text: impl Into<String>) -> Self {
        self.sections.insert(name.into(), text.into());
        self
    }

    /// Returns the text of the section `name`, if the context has one.
    #[must_use]
    pub fn section(&self, name: &str) -> Option<&str> {
        self.sections.get(name).map(String::as_str)
    }

    /// Returns the sections, sorted by name.
    pub fn sections(&self) -> impl Iterator<Item = (&str, &str)> {
        self.sections
            .iter()
            .map(|(name, text)| (name.as_str(), text.as_str()))
    }

    /// Returns `true` when the context has no section.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use similar_asserts::assert_eq;

    use super::Context;

    #[test]
    fn keeps_sections_sorted_by_name_and_replaces_a_section_of_the_same_name() {
        let context = Context::new()
            .with_section("plan", "first plan")
            .with_section("intent", "add a flag")
            .with_section("plan", "second plan");

        let sections: Vec<(&str, &str)> = context.sections().collect();

        assert_eq!(
            sections,
            [("intent", "add a flag"), ("plan", "second plan")]
        );
        assert_eq!(context.section("plan"), Some("second plan"));
        assert_eq!(context.section("patch"), None);
        assert!(
            !context.is_empty(),
            "a context with sections should not be empty"
        );
    }

    #[test]
    fn serializes_as_a_json_object_of_sections() {
        let context = Context::new().with_section("intent", "add a flag");

        let value = serde_json::to_value(&context).expect("context should serialize");

        assert_eq!(value, json!({"intent": "add a flag"}));
        assert_eq!(
            serde_json::from_value::<Context>(value).expect("context should deserialize"),
            context
        );
    }
}
