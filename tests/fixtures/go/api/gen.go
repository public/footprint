// A generator script, run with `go run gen.go`; no build includes it.

//go:build ignore

package main

import "example.com/fx/internal/store"

func main() { store.Open() }
