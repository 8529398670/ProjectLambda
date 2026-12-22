package web

import (
	fmt "fmt"
	log "log"
	debug "runtime/debug"
	strings "strings"

	fiber "github.com/gofiber/fiber/v3"

	wire "projectlambda/server/wire"
)

// recovered turns a panic into an error, so one bad request never stops the
// host. The details go to the log and never to the caller.
func ( server *Server ) recovered( c fiber.Ctx ) ( err error ) {
	defer func() {
		if cause := recover(); cause != nil {
			err = fmt.Errorf( "%s\n%s" , wire.PanicText( cause ) , debug.Stack() )
		}
	}()
	err = c.Next()
	return
}

// logFailure writes why a request failed. The address of a page's file holds a
// secret, so only the kind of address is written.
func logFailure( c fiber.Ctx , cause error ) {
	path := c.Path()
	if strings.HasPrefix( path , filesPrefix ) { path = filesPrefix + "..." }
	log.Printf( "[error] %s %q: %v" , c.Method() , path , cause )
}
