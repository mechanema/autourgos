# Changelog

## [0.3.0](https://github.com/mechanema/autourgos/compare/krixis-v0.2.0...krixis-v0.3.0) (2026-12-02)


### 🚀 Features

* **core:** implement the run state machine ([#48](https://github.com/mechanema/autourgos/issues/48)) ([acff41e](https://github.com/mechanema/autourgos/commit/acff41e69fc696bb7d0fc13b5e4413e7912b00a3)), closes [#40](https://github.com/mechanema/autourgos/issues/40)
* **decider:** add the Decider trait with mock and fallback deciders ([#47](https://github.com/mechanema/autourgos/issues/47)) ([0e0ad26](https://github.com/mechanema/autourgos/commit/0e0ad26c71c629de585b8b6e2d5a75e229f7a594)), closes [#8](https://github.com/mechanema/autourgos/issues/8)
* **sandbox:** drive a Cloudflare Container through the sandbox agent ([#49](https://github.com/mechanema/autourgos/issues/49)) ([5aeaa62](https://github.com/mechanema/autourgos/commit/5aeaa62eb10e16888058036bdda2181538f7931c)), closes [#6](https://github.com/mechanema/autourgos/issues/6)
* **website:** add the Krixis website and logo files ([#45](https://github.com/mechanema/autourgos/issues/45)) ([9d43964](https://github.com/mechanema/autourgos/commit/9d439647c6308f057cdf417383a4f9e29fd6adde))


### 🐛 Bug Fixes

* **core:** parse a patch hash with as_chunks ([#56](https://github.com/mechanema/autourgos/issues/56)) ([315d942](https://github.com/mechanema/autourgos/commit/315d942b6fb2be8c30a772d8fe9e7fa8862b1697))
* **workspace:** declare Rust 1.91, the minimum workers-rs 0.9.0 needs ([#54](https://github.com/mechanema/autourgos/issues/54)) ([67debf0](https://github.com/mechanema/autourgos/commit/67debf0e559511f8a5a3d48c4328c0d001966f56))


### 📚 Documentation

* record the agent loop decisions and refresh the roadmap ([#53](https://github.com/mechanema/autourgos/issues/53)) ([6451e65](https://github.com/mechanema/autourgos/commit/6451e65c06ae34a0182f582d5fe5b0889de8bf88))

## [0.2.0](https://github.com/mechanema/autourgos/compare/krixis-v0.1.0...krixis-v0.2.0) (2026-12-02)


### 🚀 Features

* **workspace:** split the binary crate into the autourgos-* crates ([#42](https://github.com/mechanema/autourgos/issues/42)) ([12fb606](https://github.com/mechanema/autourgos/commit/12fb6067d2fd1acf194dbd6d0b3b5b6f07413498)), closes [#39](https://github.com/mechanema/autourgos/issues/39)


### 🚨 Maintenance

* rename the project from Autourgos to Krixis ([#43](https://github.com/mechanema/autourgos/issues/43)) ([31b54dc](https://github.com/mechanema/autourgos/commit/31b54dc5ffe62b72bedb24f53116526efdbab202))


### 📚 Documentation

* add the Diátaxis documentation structure ([#37](https://github.com/mechanema/autourgos/issues/37)) ([8ffa974](https://github.com/mechanema/autourgos/commit/8ffa974c039e7c1e320fe6f1b0b8b053100055b3))
* **spec:** bootstrap the Autourgos specification ([#32](https://github.com/mechanema/autourgos/issues/32)) ([89c4a21](https://github.com/mechanema/autourgos/commit/89c4a21e2a46c2c333d7128034482fe80b7a0e8c))
* **spec:** define the gate decision rules ([#38](https://github.com/mechanema/autourgos/issues/38)) ([dd76b40](https://github.com/mechanema/autourgos/commit/dd76b40d1af7d7443704050bf9f0149f07ce9ee2)), closes [#18](https://github.com/mechanema/autourgos/issues/18)
* **spec:** write the run state machine ([#36](https://github.com/mechanema/autourgos/issues/36)) ([1276158](https://github.com/mechanema/autourgos/commit/12761588b54a227a443d482c2e83e0d9548fca8e)), closes [#19](https://github.com/mechanema/autourgos/issues/19)

## 0.1.0 (2026-12-02)


### 🚀 Features

* bootstrap autourgos as a rust binary ([a6bd22b](https://github.com/mechanema/autourgos/commit/a6bd22b49dad93c340e1bed011ecde3805f6885b))
* bootstrap autourgos as a rust binary ([077e533](https://github.com/mechanema/autourgos/commit/077e533cf18120733b2bbfa4371ed76b2f2bb479))


### 📚 Documentation

* **adr:** accept ADR-0002 and ADR-0003 ([#29](https://github.com/mechanema/autourgos/issues/29)) ([d5c3823](https://github.com/mechanema/autourgos/commit/d5c3823626364c239f9fa5cec13d9d5fcf86e0b2)), closes [#5](https://github.com/mechanema/autourgos/issues/5) [#13](https://github.com/mechanema/autourgos/issues/13)
* **adr:** host the orchestrator in a Rust Durable Object ([f92cc4b](https://github.com/mechanema/autourgos/commit/f92cc4b0b3f8d655c39deec7742552d9a458a797))
* **adr:** host the orchestrator in a Rust Durable Object ([e6d61a3](https://github.com/mechanema/autourgos/commit/e6d61a35849707570eaa2066f54d37a6d0bda239)), closes [#4](https://github.com/mechanema/autourgos/issues/4)
* **adr:** propose ingress authorization for run triggers ([4562d00](https://github.com/mechanema/autourgos/commit/4562d00093e2442d2d980c0a194908d9b0224a79))
* **adr:** propose ingress authorization for run triggers ([dad4b4b](https://github.com/mechanema/autourgos/commit/dad4b4b956b794f83aad4423a39674433a9604a5)), closes [#13](https://github.com/mechanema/autourgos/issues/13)
* **adr:** propose running the agent loop in the control plane ([d323f56](https://github.com/mechanema/autourgos/commit/d323f56a79adfcda1a6f585c3bc4a65576571016))
* **adr:** propose running the agent loop in the control plane ([752dfb6](https://github.com/mechanema/autourgos/commit/752dfb61b53a9e41e9dda75bd533a6f47b53a460)), closes [#5](https://github.com/mechanema/autourgos/issues/5)
* **roadmap:** add the roadmap and the MVP scope ([#30](https://github.com/mechanema/autourgos/issues/30)) ([102cc88](https://github.com/mechanema/autourgos/commit/102cc88e1421049eed21b7f1c03e1b72a7a33d8b)), closes [#24](https://github.com/mechanema/autourgos/issues/24)
