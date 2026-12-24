import { desktop } from "./desktop";
import { part } from "./dom";
import { stateAt } from "./replay";
import type { Session } from "./session";
import recording from "./session.json";

/** The moment to show: the fix is applied and its tests have passed. */
const AT = 24_000;

// The card borrows the window from the page, so the two cannot drift apart.
const page = new DOMParser().parseFromString(await (await fetch("/")).text(), "text/html");
const shot = part(document.body, "shot");
shot.append(document.importNode(part(page.body, "desk"), true));
const requested = Number(new URLSearchParams(location.search).get("t"));
desktop(shot)(stateAt(recording as Session, requested || AT));

// Start at the last change, so the diff is what people see.
const card = [...shot.querySelectorAll<HTMLElement>(".d-card")].at(-1);
if (card) part(shot, "d-rows").scrollTop += card.getBoundingClientRect().top - part(shot, "d-rows").getBoundingClientRect().top - 12;
