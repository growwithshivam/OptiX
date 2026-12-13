const KEY = "invitation";

/**
 * The secret of an invitation link comes after the #. Signing in on the way would lose it, so it waits
 * in this tab, and it leaves the address bar so it is not bookmarked or shared by accident.
 */
export function keepInvite() {
  if (location.pathname !== "/join" || location.hash.length < 2) return;
  sessionStorage.setItem(KEY, location.hash.slice(1));
  history.replaceState(history.state, "", "/join");
}
export const dropInvite = () => sessionStorage.removeItem(KEY);
export const takeInvite = () => sessionStorage.getItem(KEY) ?? "";
