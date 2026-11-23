/** Surname and full given name. Teams keep their complete registered name. */
export function bracketName(name: string, team = false): string {
  const words = name.trim().split(/\s+/);
  return team ? words.join(" ") : words.slice(0, 2).join(" ");
}
