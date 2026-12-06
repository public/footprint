module example.com/app

go 1.22

require (
	example.com/lib v0.0.0
	example.com/extra/v2 v2.0.0
	b.com/b v1.0.0
)

replace example.com/extra/v2 => ../extra/v2
