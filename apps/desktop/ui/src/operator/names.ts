/** The first letter of a given name as an initial; a hyphenated name gives one for each part. */
function initial(given: string): string {
  return given
    .split("-")
    .filter((part) => part.length > 0)
    .map((part) => `${part[0].toUpperCase()}.`)
    .join("-");
}

/**
 * A name as the old program printed it in the bracket: the surname and the initials, "Petrov M."
 * for "Petrov Mikhail", "Petrov M. S." with a patronymic. The surname comes first and stays whole,
 * a hyphenated one too. A single word stays as it is, and a team's name is never shortened.
 */
export function shortName(name: string, team = false): string {
  const trimmed = name.trim();
  if (team) return trimmed;
  const [surname, ...given] = trimmed.split(/\s+/);
  if (given.length === 0) return trimmed;
  return [surname, ...given.map(initial)].join(" ");
}
