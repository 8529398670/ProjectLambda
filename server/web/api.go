package web

import (
	io "io"
	mime "mime"
	strconv "strconv"
	strings "strings"

	fiber "github.com/gofiber/fiber/v3"

	encryption "projectlambda/server/encryption"
	wire "projectlambda/server/wire"
)

const apiPath = "/_host/api"

// api turns an HTTP request into one for the dispatcher, and its envelope back
// into HTTP.
func ( server *Server ) api( c fiber.Ctx ) ( err error ) {
	// A browser asks with OPTIONS before it sends JSON to another site. That
	// gets the same refusal as any other method, so the browser stops there.
	if c.Method() != fiber.MethodPost {
		c.Set( fiber.HeaderAllow , fiber.MethodPost )
		err = wire.NotPost()
		return
	}
	kind , _ , mime_err := mime.ParseMediaType( c.Get( fiber.HeaderContentType ) )
	if mime_err != nil || kind != fiber.MIMEApplicationJSON {
		err = wire.BadRequest( "The request must be application/json." )
		return
	}
	body , err := readBody( c , server.settings.CallSize )
	if err != nil { return }
	sent := wire.Sent{ Body: body , Cookie: strings.Clone( c.Cookies( server.cookieName() ) ) }
	if scheme , key , found := strings.Cut( c.Get( fiber.HeaderAuthorization ) , " " ); found && strings.EqualFold( scheme , "Bearer" ) {
		key = strings.Clone( strings.TrimSpace( key ) )
		sent.Bearer = &key
	}
	headers := &c.Request().Header
	if origin := headers.Peek( fiber.HeaderOrigin ); origin != nil {
		text := string( origin )
		sent.Origin = &text
	}
	sent.Idempotency = headers.Peek( "Idempotency-Key" ) != nil
	err = sendEnvelope( c , server.dispatcher.Answer( c.Context() , sent ) )
	return
}

// drainLimit is how much of a body that is too big is still read, so that the
// other side finishes sending and gets the answer. Cloudflare stops at the same
// size.
const drainLimit = 100 * 1000 * 1000

// readBody reads a body of at most limit bytes, as it was sent: a compressed one
// is not unpacked, because it could be of any size inside.
func readBody( c fiber.Ctx , limit int64 ) ( body []byte , err error ) {
	stream := c.Request().BodyStream()
	if stream == nil {
		body = c.BodyRaw()
		if size := int64( len( body ) ); size > limit { body , err = nil , wire.TooBig( limit , size ) }
		return
	}
	body , read_err := io.ReadAll( io.LimitReader( stream , limit + 1 ) )
	size := int64( len( body ) )
	switch {
	case read_err != nil:
		body , err = nil , wire.BadRequest( "The request did not arrive whole." )
	case size > limit:
		body = nil
		rest , drain_err := io.Copy( io.Discard , io.LimitReader( stream , drainLimit - size ) )
		size += rest
		if declared := int64( c.Request().Header.ContentLength() ); declared > size { size = declared }
		if drain_err != nil || size >= drainLimit { c.Set( fiber.HeaderConnection , "close" ) }
		err = wire.TooBig( limit , size )
	}
	return
}

// cookieName has the __Host- prefix, with which a browser takes the cookie only
// over HTTPS and from this host itself. Browsers refuse that over plain HTTP.
func ( server *Server ) cookieName() ( name string ) {
	name = "lambda"
	if server.settings.HTTPS { name = "__Host-lambda" }
	return
}

func sendEnvelope( c fiber.Ctx , envelope wire.Envelope ) ( err error ) {
	if envelope.Error != nil && envelope.Error.RetryAfter > 0 { c.Set( fiber.HeaderRetryAfter , strconv.Itoa( envelope.Error.RetryAfter ) ) }
	c.Set( fiber.HeaderContentType , fiber.MIMEApplicationJSON )
	err = c.Status( envelope.Status ).Send( envelope.JSON() )
	return
}

// apiFailure is the envelope for a request that never reached the dispatcher.
func apiFailure( status int ) ( envelope wire.Envelope ) {
	failure := wire.HostFailed()
	if status < 500 { failure = wire.BadRequest( "The request could not be read." ) }
	envelope = wire.Failed( encryption.NewUUID() , failure )
	return
}
