// SPDX-FileCopyrightText: Copyright (C) Nicolas Lamirault <nicolas.lamirault@gmail.com>
// SPDX-License-Identifier: Apache-2.0

// @ts-check
import { defineConfig } from "astro/config";

// No `site` option: the website has no public hostname yet. Without it, Astro builds no
// absolute URLs, and @astrojs/sitemap writes nothing, so the sitemap is left out until launch.
// https://astro.build/config
export default defineConfig({
  trailingSlash: "always",
});
