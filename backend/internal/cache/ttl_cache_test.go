package cache

import (
	"sync"
	"testing"
	"time"
)

func TestTTLCache_SetGetExpiryTakeDelete(t *testing.T) {
	c := NewTTLCache[string, int](10, 0)
	defer c.Stop()

	c.Set("a", 42, 80*time.Millisecond)
	if v, ok := c.Get("a"); !ok || v != 42 {
		t.Fatalf("expected (42, true), got (%d, %v)", v, ok)
	}

	// Take is single-use
	if v, ok := c.Take("a"); !ok || v != 42 {
		t.Fatalf("expected Take (42, true), got (%d, %v)", v, ok)
	}
	if _, ok := c.Get("a"); ok {
		t.Fatal("expected key 'a' to be removed after Take")
	}

	// Expiry
	c.Set("b", 7, 20*time.Millisecond)
	time.Sleep(35 * time.Millisecond)
	if _, ok := c.Get("b"); ok {
		t.Fatal("expected key 'b' to be expired")
	}

	// Delete
	c.Set("c", 9, time.Minute)
	c.Delete("c")
	if _, ok := c.Get("c"); ok {
		t.Fatal("expected key 'c' to be deleted")
	}
}

func TestTTLCache_MaxSizeEvictsEarliest(t *testing.T) {
	c := NewTTLCache[string, string](2, 0)
	defer c.Stop()

	c.Set("short", "1", 50*time.Millisecond)
	c.Set("long", "2", time.Minute)
	c.Set("newest", "3", time.Minute)

	if c.Len() != 2 {
		t.Fatalf("expected cache size 2, got %d", c.Len())
	}
	if _, ok := c.Get("short"); ok {
		t.Fatal("expected earliest-expiring key 'short' to be evicted")
	}
	if _, ok := c.Get("long"); !ok {
		t.Fatal("expected 'long' to remain")
	}
	if _, ok := c.Get("newest"); !ok {
		t.Fatal("expected 'newest' to remain")
	}
}

func TestTTLCache_UpdateAndCleanupStop(t *testing.T) {
	c := NewTTLCache[string, int](100, 15*time.Millisecond)
	defer c.Stop()

	var wg sync.WaitGroup
	for i := 0; i < 10; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			c.Update("counter", time.Minute, func(cur int, exists bool) int {
				return cur + 1
			})
		}()
	}
	wg.Wait()

	if v, ok := c.Get("counter"); !ok || v != 10 {
		t.Fatalf("expected counter=10, got (%d, %v)", v, ok)
	}

	c.Set("ephemeral", 1, 10*time.Millisecond)
	time.Sleep(45 * time.Millisecond)
	if c.Len() != 1 {
		t.Fatalf("expected periodic cleanup to purge expired key, len=%d", c.Len())
	}

	// Double Stop must be safe
	c.Stop()
	c.Stop()
}
