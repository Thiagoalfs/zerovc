type ResetHandler = () => void | Promise<void>;

const handlers = new Set<ResetHandler>();

/**
 * Registers a store reset callback invoked during logout or session teardown.
 * Allows authStore to clear all domain stores without importing them directly.
 */
export function registerSessionReset(fn: ResetHandler): () => void {
  handlers.add(fn);
  return () => handlers.delete(fn);
}

/**
 * Runs every registered session reset handler, isolating individual failures.
 */
export async function runAllSessionResets(): Promise<void> {
  for (const fn of handlers) {
    try {
      await fn();
    } catch {}
  }
}
