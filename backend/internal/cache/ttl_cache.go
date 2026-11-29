package cache

import (
	"sync"
	"time"
)

type entry[V any] struct {
	value     V
	expiresAt time.Time
}

// TTLCache is a bounded, thread-safe in-memory key-value cache with per-entry TTL.
type TTLCache[K comparable, V any] struct {
	mu       sync.RWMutex
	entries  map[K]entry[V]
	maxSize  int
	stopOnce sync.Once
	stopCh   chan struct{}
}

// NewTTLCache creates a TTLCache with an optional maxSize (<= 0 means unbounded)
// and optional periodic cleanup goroutine (cleanupInterval <= 0 disables background cleanup).
func NewTTLCache[K comparable, V any](maxSize int, cleanupInterval time.Duration) *TTLCache[K, V] {
	c := &TTLCache[K, V]{
		entries: make(map[K]entry[V]),
		maxSize: maxSize,
		stopCh:  make(chan struct{}),
	}
	if cleanupInterval > 0 {
		go c.cleanupLoop(cleanupInterval)
	}
	return c
}

func (c *TTLCache[K, V]) cleanupLoop(interval time.Duration) {
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		select {
		case <-ticker.C:
			c.purgeExpired(time.Now())
		case <-c.stopCh:
			return
		}
	}
}

// Stop terminates the background cleanup goroutine if running.
func (c *TTLCache[K, V]) Stop() {
	c.stopOnce.Do(func() {
		close(c.stopCh)
	})
}

func (c *TTLCache[K, V]) purgeExpired(now time.Time) {
	c.mu.Lock()
	for k, e := range c.entries {
		if !now.Before(e.expiresAt) {
			delete(c.entries, k)
		}
	}
	c.mu.Unlock()
}

// evictLocked enforces maxSize before inserting a new key. Caller must hold c.mu.Lock().
func (c *TTLCache[K, V]) evictLocked(now time.Time) {
	if c.maxSize <= 0 || len(c.entries) < c.maxSize {
		return
	}
	for k, e := range c.entries {
		if !now.Before(e.expiresAt) {
			delete(c.entries, k)
		}
	}
	for len(c.entries) >= c.maxSize {
		var oldestKey K
		var oldestExp time.Time
		first := true
		for k, e := range c.entries {
			if first || e.expiresAt.Before(oldestExp) {
				oldestKey = k
				oldestExp = e.expiresAt
				first = false
			}
		}
		if first {
			break
		}
		delete(c.entries, oldestKey)
	}
}

// Get returns the cached value if present and not expired.
func (c *TTLCache[K, V]) Get(key K) (V, bool) {
	c.mu.RLock()
	e, ok := c.entries[key]
	c.mu.RUnlock()
	if !ok || !time.Now().Before(e.expiresAt) {
		var zero V
		return zero, false
	}
	return e.value, true
}

// Set stores val under key with the given ttl.
func (c *TTLCache[K, V]) Set(key K, val V, ttl time.Duration) {
	now := time.Now()
	c.mu.Lock()
	if _, exists := c.entries[key]; !exists {
		c.evictLocked(now)
	}
	c.entries[key] = entry[V]{
		value:     val,
		expiresAt: now.Add(ttl),
	}
	c.mu.Unlock()
}

// Update atomically reads (if unexpired), transforms, and writes a key with ttl.
func (c *TTLCache[K, V]) Update(key K, ttl time.Duration, fn func(current V, exists bool) V) V {
	now := time.Now()
	c.mu.Lock()
	defer c.mu.Unlock()

	var cur V
	e, ok := c.entries[key]
	if ok && now.Before(e.expiresAt) {
		cur = e.value
	} else {
		if ok {
			delete(c.entries, key)
		}
		ok = false
		c.evictLocked(now)
	}

	next := fn(cur, ok)
	c.entries[key] = entry[V]{
		value:     next,
		expiresAt: now.Add(ttl),
	}
	return next
}

// Take atomically retrieves and deletes key, returning false if missing or expired.
func (c *TTLCache[K, V]) Take(key K) (V, bool) {
	now := time.Now()
	c.mu.Lock()
	e, ok := c.entries[key]
	if ok {
		delete(c.entries, key)
	}
	c.mu.Unlock()
	if !ok || !now.Before(e.expiresAt) {
		var zero V
		return zero, false
	}
	return e.value, true
}

// Delete removes key from the cache.
func (c *TTLCache[K, V]) Delete(key K) {
	c.mu.Lock()
	delete(c.entries, key)
	c.mu.Unlock()
}

// Len returns the number of entries currently in the map (including unexpired/unpurged).
func (c *TTLCache[K, V]) Len() int {
	c.mu.RLock()
	n := len(c.entries)
	c.mu.RUnlock()
	return n
}
