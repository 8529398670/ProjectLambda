// Package web is the HTTP side of the host: addresses, headers and rate
// limits. What a request means is decided elsewhere.
package web

import (
	context "context"
	errors "errors"
	net "net"
	http "net/http"
	strconv "strconv"
	time "time"

	fiber "github.com/gofiber/fiber/v3"

	config "projectlambda/server/config"
	encryption "projectlambda/server/encryption"
	wire "projectlambda/server/wire"
)

const (
	// bodyInMemory is how much of a body is read before its route runs. The
	// route reads the rest, and decides how much that may be.
	bodyInMemory = 64 * 1024
	// headerLimit leaves room for the cookies of other sites on the domain.
	headerLimit = 16 * 1024
	// drainWait is how long a stop waits for requests to finish. It has to be
	// shorter than what `docker stop` allows.
	drainWait = 10 * time.Second
)

// Server answers every request to the host.
type Server struct {
	app      *fiber.App
	settings *config.Settings
	limits   *Limits
	// dispatcher answers everything sent to the API.
	dispatcher *wire.Dispatcher
}

// New makes the server. It does not listen yet.
func New( settings *config.Settings , dispatcher *wire.Dispatcher ) ( server *Server ) {
	server = &Server{ settings: settings , limits: NewLimits() , dispatcher: dispatcher }
	server.app = fiber.New( fiber.Config{
		AppName:   "ProjectLambda",
		// The server's own limit would hang up while the other side is still
		// sending, and the answer would be lost. So routes read bodies
		// themselves (see readBody).
		StreamRequestBody: true,
		BodyLimit:         bodyInMemory,
		DisablePreParseMultipartForm: true,
		ReadBufferSize: headerLimit,
		// Without timeouts, a few stalled connections hold their sockets until
		// there are none left. An answer may take as long as Cloudflare waits.
		ReadTimeout:  60 * time.Second,
		WriteTimeout: 110 * time.Second,
		IdleTimeout:  75 * time.Second,
		// Exactly one spelling of an address reaches a route, so nothing that
		// looks at the path can be passed by with another one.
		CaseSensitive: true,
		StrictRouting: true,
		// The visitor's address is believed only from the tunnel.
		TrustProxy:         true,
		TrustProxyConfig:   fiber.TrustProxyConfig{ Proxies: settings.TrustedProxies },
		ProxyHeader:        "CF-Connecting-IP",
		EnableIPValidation: true,
		ErrorHandler:       server.failed,
	} )
	server.app.Use( server.headers )
	server.app.Use( server.recovered )
	server.app.Use( server.limited )
	server.app.Get( healthPath , server.health )
	server.app.All( apiPath , server.api )
	return
}

// Serve listens until ctx ends, and then waits for open requests to finish.
func ( server *Server ) Serve( ctx context.Context ) ( err error ) {
	address := net.JoinHostPort( server.settings.ListenHost , strconv.Itoa( server.settings.Port ) )
	err = server.app.Listen( address , fiber.ListenConfig{
		DisableStartupMessage: true,
		GracefulContext:       ctx,
		ShutdownTimeout:       drainWait,
	} )
	return
}

// failed answers every request that did not work: the API with an envelope, and
// everything else with the plain name of its status. What went wrong inside is
// for the log only.
func ( server *Server ) failed( c fiber.Ctx , cause error ) ( err error ) {
	status := fiber.StatusInternalServerError
	var known *fiber.Error
	var failure *wire.Error
	switch {
	case errors.As( cause , &failure ):
		status = failure.Status
	case errors.As( cause , &known ):
		status = known.Code
	}
	// A request that could not be read whole fails before any route. Its address
	// is not known then, so it is answered like a call, because only the API
	// takes a body. It has no headers yet, and it is no failure of the host.
	routed := c.Locals( routedMark ) != nil
	if !routed {
		server.setHeaders( c )
		status = fiber.StatusBadRequest
	}
	if status >= 500 { logFailure( c , cause ) }
	if !routed || c.Path() == apiPath {
		envelope := apiFailure( status )
		if failure != nil { envelope = wire.Failed( encryption.NewUUID() , failure ) }
		err = sendEnvelope( c , envelope )
		return
	}
	if failure != nil && failure.RetryAfter > 0 { c.Set( fiber.HeaderRetryAfter , strconv.Itoa( failure.RetryAfter ) ) }
	c.Set( fiber.HeaderContentType , fiber.MIMETextPlainCharsetUTF8 )
	err = c.Status( status ).SendString( http.StatusText( status ) )
	return
}
