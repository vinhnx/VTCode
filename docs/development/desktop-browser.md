# Desktop browser

Part of the [VT Code Desktop Workspace](desktop-workspace.md).

The desktop app has a live WebKit browser that you and the agent share. You can browse in it yourself. The agent can use
it only through the `computer_use` tool, on sites you approve. The command line has no such browser and keeps the
[isolated preview](../user-guide/computer-use.md).

## Browse

Open the side pane's **Browser** tab and type an address. Public pages load over `https`, and servers on this Mac,
such as `localhost:3000`, also over `http`. Addresses inside your own network, `file:` pages, and addresses that carry
a password
do not. Downloads, uploads, camera, microphone, and location are off.

- **Links** in a conversation open here. Turn this off in the tab's menu to use your default browser.
- **Width** in the menu shows a page at tablet or phone width.
- **Keep cookies** decides how long you stay signed in: until the app quits (the default), per session, or shared
  across sessions and restarts. With **per session**, a page that you open before the first message loads again when
  you send it, because the session starts with its own cookies. **Clear browsing data** removes everything. Cookies
  from other browsers are never read.
- **Show in small window** shrinks the page to a window over the conversation.

## The small window

A page that the agent opens starts in the small window, unless the side pane already shows the Browser tab. Drag its
title to another corner, or choose one from its menu. A click on the page makes it large; the small page itself never
receives clicks. Closing it closes the page.

There is one page, and it is in one place at a time. When you switch the side pane to another tab while the agent works,
the page moves to the small window by itself. While the agent has control, the page and **Stop** are always on screen,
also over Settings and in Zen.

The agent can ask for the side pane. That is ignored when the pane would cover the conversation, when a dialog is open,
or when you made the page small during the same turn. It never takes the keyboard from the composer.

## The agent on a page

1. The agent names a site. You approve that exact origin, and the approval lasts until the turn ends. Another site asks
   again, also when a link or a redirect leads there. A page that the agent names is approved before it loads.
2. The agent looks at the page, acts, and looks again until the task is done or its action budget is used up. A cursor
   shows where it is. Your own pointer does not move.
3. Control ends when the turn ends. It ends at once when you press **Stop**, click or type in the full-size page, go to
   another address, close the page, or switch to another thread. It also ends when a dialog opens over the page. After
   you take the page back, the sites you approved earlier in the turn need approval again.

The agent cannot type into password, one-time-code, or card fields, cannot copy or paste, and cannot upload or download.
Sign in yourself on the page, and then ask the agent to go on.

## Limits to know about

- An approved site can still try to mislead the agent on that site. What a page says is given to the model as untrusted
  content, but no filter is perfect. Approve only sites that you trust with the task.
- The agent acts as you wherever you are signed in.
- Approval names the site that shows. It does not limit where the page itself sends data.
- A page can disguise a secret field as an ordinary one. The check reads what the page declares. Fields that it cannot
  inspect, such as those in a frame of another site or in an embedded document, count as secret.
- An approved page can hold frames of other sites. The agent sees them and can click in them, but cannot type there.
- **Stop** is on screen inside the app. It is not visible while another app covers the window or the window is minimized,
  and the agent goes on working then.
- Home networks with IPv6 can give their devices public addresses. The browser cannot tell those from the internet, so
  it relies on the router's firewall and on each device to refuse strangers.
- Screenshots go to the model provider named in the approval. They are not written to the conversation, archives, or
  logs.
- A click by the agent can make a page write to the clipboard, as any click can.
- HTML drag and drop does not work for the agent. Drags that a page handles with mouse events, such as sliders, do.
- A local page cannot show another local page inside a frame.

## How it is guarded

| Guard | Where |
| --- | --- |
| Which addresses may load, and block rules for WebKit | `vtcode-browser-policy` |
| Proxy that resolves a name, checks the address, and connects to that address only | `EgressProxy` in `vtcode-browser-policy` |
| Page setup, native input, secret field check | `src/desktop/browser/` in `vtcode-desktop` |
| Who has control, checked before every single input | `view/web_control.rs` and `view/web_control/steps.rs` |
| Matching answers to requests, size limits, deadlines | `src/cli/desktop_server/browser_link.rs` |
| Approval, action budget, untrusted-content note, redaction | `handlers/computer_use/pane/` in the run loop |

WebKit reaches loopback and some link-local addresses without the proxy. The block rules, together with switching off
WebRTC and WebTransport, close that gap. The app therefore refuses to show any page when a rule or a switch is missing.
The two switches are private WebKit settings, so each macOS release needs the network checks again.

A page in the small window keeps a 1280 by 800 layout and is drawn smaller. Screenshots and positions therefore stay at
full size. After the page changes its size, input that relies on an older screenshot is refused until the agent has
looked again.
