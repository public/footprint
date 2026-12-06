package outer

import (
	"example.com/inner/y"
	notmine "example.com/outer/inner/y"
)

func X() { y.Y(); notmine.Y() }
