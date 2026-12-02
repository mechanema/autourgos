// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

// Site identity and the addresses pages link to. The description is the first sentence of
// docs/specification.md.

const repository = "https://github.com/mechanema/krixis";

/** A file of the repository on its main branch. */
const blob = (path: string) => `${repository}/blob/main/${path}`;

export const site = {
  name: "Krixis",
  tagline: "Issues in. Verified pull requests out.",
  description:
    "Krixis is an agentic software factory in Rust on Cloudflare that turns an intent into a verified pull request.",
  repository,
  organization: { name: "Mechanema", url: "https://github.com/mechanema" },
  license: "Apache-2.0",
  specification: blob("docs/specification.md"),
  roadmap: blob("docs/roadmap.md"),
};

/** Sections of the home page, in navigation order. Absolute, so they also work from the 404 page. */
export const sections = [
  { href: "/#run", name: "How a run works" },
  { href: "/#principles", name: "Principles" },
  { href: "/#architecture", name: "Architecture" },
  { href: "/#status", name: "Status" },
] as const;
