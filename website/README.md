# Krixis website

Static [Astro](https://astro.build) site that presents Krixis on one page. It is built with [bun](https://bun.sh) and is
ready for Cloudflare Workers Static Assets. It is not deployed.

## Pages

| Page  | Content                                                                                   |
| ----- | ----------------------------------------------------------------------------------------- |
| `/`   | Hero, how a run works, the principles, the architecture, the MVP scope and the roadmap    |
| `404` | Unknown addresses (`not_found_handling: "404-page"` in `wrangler.jsonc`), with a way home |

## Content

Every fact on the home page comes from the documentation of this repository:

- the run states and the gate outcomes: [specification](../docs/specification.md), section 6;
- the principles: [specification](../docs/specification.md), section 2;
- the architecture flow: [specification](../docs/specification.md), sections 4 and 9, and
  [architecture](../docs/explanation/architecture.md);
- the MVP scope and the four phases: [roadmap](../docs/roadmap.md).

When one of these documents changes, update `src/pages/index.astro` in the same pull request.

## Design and Themes

The design is the approved mockup. `src/styles/global.css` holds its tokens: the logo colors (lid, left face, right
face, ink, ground), and every other color mixed from them. The fonts are self-hosted from `@fontsource`: Unbounded 600
for display, IBM Plex Sans 400 and 600 for text, and IBM Plex Mono 400 and 600 for code.

The lockup in the header is inline, so the wordmark follows the theme. `public/favicon.svg` is the colored mark.

The theme switch in the footer offers System, Light and Dark. System follows `prefers-color-scheme`. Light and Dark
are stored in `localStorage` under the `theme` key, and an inline script in `<head>` applies the stored choice before
the first paint. The lid of the hero cube lifts once on load, and stays still with `prefers-reduced-motion`.

## Layout

```text
website/
├── astro.config.mjs        # no `site` option yet, trailing slashes
├── wrangler.jsonc          # Workers Static Assets, no workers.dev URL, no preview URLs, no routes
├── public/                 # favicon.svg
└── src/
    ├── components/         # Lockup (inline SVG), ThemeSwitch
    ├── data/site.ts        # site identity, repository links, navigation
    ├── layouts/Base.astro  # head, theme bootstrap, header, footer
    ├── pages/              # index.astro, 404.astro
    └── styles/global.css   # tokens, fonts and layout
```

## Development

Requires [bun](https://bun.sh) and Node.js 22.23.4 or later, the minimum of Astro 7.4.

```bash
make install   # bun install
make dev       # Astro dev server on http://localhost:4321
make build     # build the static site into dist/
make check     # astro check
make preview   # build, then serve dist/ with wrangler dev on http://localhost:8787
make clean     # remove dist/, .astro/ and .wrangler/
```

Without make, `bun install`, `bun run dev`, `bun run build` and `bun run astro check` do the same. `bun run preview`
serves `dist/` with Astro's preview server on <http://localhost:4321> instead of wrangler.

`astro check` needs TypeScript 6: it refuses TypeScript 7.0, so `typescript` is pinned to 6.0.3.

## Deployment

Not deployed. `wrangler.jsonc` sets `workers_dev: false` and `preview_urls: false`, and declares no routes and no
custom domain, so no public URL exists. Astro's `site` option is unset, so the pages carry no canonical URL and the
build writes no sitemap: `@astrojs/sitemap` skips its output without `site`. Set both when the website gets a
hostname.
