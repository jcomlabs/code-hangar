// Recovery › Past actions: a Review & clean delete that went past a link hold after the person's
// explicit local approval (AI Connector only). RecoveryView uses this only in
// the Connector build, so the Local bundle leaves it out (scripts/check-frontend-edition.mjs).

/** "1 link kept; deleted after your local approval". A record made by an older
 *  version after an AI's Yes says so, instead of claiming an approval it never recorded. */
export function linkHoldPassWords(pass: { linksKept: number; answeredBy: string }): string {
  const links = `${pass.linksKept.toLocaleString("en-US")} ${pass.linksKept === 1 ? "link" : "links"}`;
  const byPerson = pass.answeredBy.trim() === "" || /^you\b/i.test(pass.answeredBy.trim());
  return byPerson
    ? `${links} kept; deleted after your local approval`
    : `${links} kept; deleted after ${pass.answeredBy.trim()} answered Yes in an older version of Code Hangar`;
}
