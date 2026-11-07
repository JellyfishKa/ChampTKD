export type Route = "operator" | "board" | "equipment";

/** `#/board` and `#/equipment`; anything else, the operator's screen. */
export function routeOf(hash: string): Route {
  switch (hash) {
    case "#/board":
      return "board";
    case "#/equipment":
      return "equipment";
    default:
      return "operator";
  }
}
