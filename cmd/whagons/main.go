// Command whagons is the Whagons CLI.
package main

import (
	"os"

	"github.com/Whagons-International/whagons-cli/internal/cli"
)

func main() {
	os.Exit(cli.Execute(os.Args[1:]))
}
