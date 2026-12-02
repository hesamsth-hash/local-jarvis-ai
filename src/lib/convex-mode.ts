// The JARVIS console itself is fully local; Convex only ever backs the optional
// command-history sync. Without VITE_CONVEX_URL there is no deployment to talk
// to, so the app boots straight into the console and skips the cloud queries
// instead of retrying a placeholder endpoint forever.
export const CONVEX_ENABLED = Boolean(import.meta.env.VITE_CONVEX_URL);
