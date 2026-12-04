export type Loadable<T> =
  | { readonly state: "idle" }
  | { readonly state: "loading" }
  | { readonly state: "ok"; readonly value: T }
  | { readonly state: "error"; readonly reason: string };

export const IDLE: Loadable<never> = { state: "idle" };
export const LOADING: Loadable<never> = { state: "loading" };
