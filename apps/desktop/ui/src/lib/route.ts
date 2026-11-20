export type Route = "operator" | "board" | "equipment" | "secretary" | "lan";

/** Named screens, with the operator as the fallback. */
export function routeOf(hash: string): Route {
  switch (hash) {
    case "#/board":
      return "board";
    case "#/equipment":
      return "equipment";
    case "#/secretary":
      return "secretary";
    case "#/lan":
      return "lan";
    default:
      return "operator";
  }
}
