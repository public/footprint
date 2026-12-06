package cgo_test

import (
	"testing"

	"example.com/app/cgo"
)

func TestX(t *testing.T) { cgo.C() }
