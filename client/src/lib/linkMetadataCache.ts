import { LinkMetadata } from '../types';
import { api } from './api';

const metadataCache = new Map<string, LinkMetadata | null>();
const pendingRequests = new Map<string, Promise<LinkMetadata | null>>();

export function hasCachedLinkMetadata(url: string): boolean {
  return metadataCache.has(url);
}

export function getCachedLinkMetadata(url: string): LinkMetadata | null {
  return metadataCache.get(url) ?? null;
}

/**
 * Fetches link metadata with in-memory caching and single-flight request deduplication.
 */
export function fetchLinkMetadataCached(url: string): Promise<LinkMetadata | null> {
  if (metadataCache.has(url)) {
    return Promise.resolve(metadataCache.get(url) ?? null);
  }

  let pending = pendingRequests.get(url);
  if (!pending) {
    pending = api.linkPreview
      .getMetadata(url)
      .then((res) => {
        metadataCache.set(url, res);
        return res;
      })
      .catch((err) => {
        metadataCache.set(url, null);
        throw err;
      })
      .finally(() => {
        pendingRequests.delete(url);
      });
    pendingRequests.set(url, pending);
  }

  return pending;
}
