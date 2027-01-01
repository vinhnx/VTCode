<!-- markdownlint-disable MD013 -->
# vtcode-browser-policy

[Root AGENTS.md](../../../AGENTS.md) | Security policy for the desktop browser: which pages load and which addresses traffic may reach. No UI, WebKit, or provider code.

- `PageUrl` is the only way to name a page: parse once at the boundary, then pass the type. Its `Debug` and every error omit path and query.
- Address decisions come from `vtcode_commons::network_guard`; never fork a range list here.
- `EgressProxy` reaches public addresses only and dials the exact address it checked. It has no loopback exception.
- WebKit connects to loopback, link-local, and some IPv6 literals without using the proxy, so `content_rules()` is a required second half of the boundary, not an optimisation. A host that cannot install them must not load pages.
- Rules exempt loopback only for the top frame of a loopback page, so a local page cannot show local iframes (Storybook, for example). The rule tests the top page, not the requesting frame.
- Keep `PageUrl` and the rule patterns in step; tests compare them.
- Which sites the agent may act on is decided by the run loop (`computer_use/pane/`), per origin and turn, never here.
