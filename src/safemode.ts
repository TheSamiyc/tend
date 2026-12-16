// Safe mode: start tend without anything that changes it, so a theme, a layout
// or an addon that breaks tend can be fixed or removed from inside the app.
//
// In safe mode no addon runs, the look is the default (Minimal, no changes,
// no theme files), and the layouts are tend's own. Nothing is deleted or
// changed on disk: changes made in safe mode aren't saved, and leaving safe
// mode brings everything back.
//
// tend starts in safe mode when asked (the command bar, Appearance), or by
// itself when the last starts didn't finish: each start counts up, and the
// count goes back to 0 once tend has drawn its first page.

const SAFE_KEY = "tend.safe";
const STARTS_KEY = "tend.starts";
/** Starts in a row that didn't finish before tend starts safe by itself. */
const FAILED_STARTS = 2;

function read(store: Storage | undefined, key: string): string | null {
  try { return store?.getItem(key) ?? null; } catch { return null; }
}

const failedBefore = Number(read(globalThis.localStorage, STARTS_KEY) ?? 0) || 0;
const asked = read(globalThis.sessionStorage, SAFE_KEY) === "1";

/** Why tend is in safe mode, or null when it isn't. */
export const safeReason: "asked" | "crashed" | null = asked ? "asked" : failedBefore >= FAILED_STARTS ? "crashed" : null;
export const safeMode = safeReason !== null;

try { localStorage.setItem(STARTS_KEY, String(failedBefore + 1)); } catch { /* storage off: no crash detection */ }

/** tend drew its first page: this start finished. */
export function startFinished() {
  try { localStorage.setItem(STARTS_KEY, "0"); } catch { /* ignore */ }
}

/** Start again in safe mode, or normally. */
export function restart(safe: boolean) {
  try {
    if (safe) sessionStorage.setItem(SAFE_KEY, "1");
    else sessionStorage.removeItem(SAFE_KEY);
    localStorage.setItem(STARTS_KEY, "0");
  } catch { /* ignore */ }
  location.reload();
}
