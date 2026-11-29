package models

import "testing"

func TestDefaultEveryonePermissions(t *testing.T) {
	if DefaultEveryonePermissions != 642688 {
		t.Fatalf("DefaultEveryonePermissions = %d, want 642688", DefaultEveryonePermissions)
	}
}
