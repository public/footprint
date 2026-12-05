package main

import (
	"fmt"

	"example.com/fx/api"
	"example.com/fx/internal/store"
	"example.com/fx/missing"
	"github.com/pkg/errors"
	"golang.org/x/sync/errgroup"
)

func main() {
	fmt.Println(api.Name, store.Open, missing.X, errors.New, errgroup.Group{})
}
