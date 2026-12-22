package web

import (
	regexp "regexp"
	strings "strings"

	fiber "github.com/gofiber/fiber/v3"
)

// kind is which group of addresses a path belongs to. The headers follow from
// it alone, so an answer that is an error has them too.
type kind int

const (
	kindShellPage kind = iota // the shell's one HTML file, at every address of an app
	kindShellFile
	kindLibrary
	kindPageFile
	kindOther // the API, the health check, and everything unknown under /_host/
)

const (
	hostPrefix    = "/_host/"
	shellPrefix   = "/_host/shell/"
	libraryPrefix = "/_host/lib/"
	filesPrefix   = "/_host/files/"
)

// shellPages are the shell's own addresses under /_host/.
var shellPages = map[string]bool{ "/_host/sign-in": true , "/_host/setup": true , "/_host/account": true }

// The secret goes into a header, so nothing but the characters it can have may
// pass. Whether it is a real one is checked when the file is served.
var pageFilePath = regexp.MustCompile( `^/_host/files/([A-Za-z0-9_-]{1,128})/` )

// kindOf sorts a path. files is the start of a page file's address, up to and
// including the / after its secret.
func kindOf( path string ) ( result kind , files string ) {
	result = kindOther
	switch {
	case path == "/_host":
	case !strings.HasPrefix( path , hostPrefix ) , shellPages[ path ]:
		result = kindShellPage
	case strings.HasPrefix( path , shellPrefix ):
		result = kindShellFile
	case strings.HasPrefix( path , libraryPrefix ):
		result = kindLibrary
	default:
		files = pageFilePath.FindString( path )
		if files != "" { result = kindPageFile }
	}
	return
}

type routedKey struct{}

// routedMark is set on every request that reached the first route.
var routedMark = routedKey{}

func ( server *Server ) headers( c fiber.Ctx ) ( err error ) {
	// Fiber also comes here with a request that has failed already, and has then
	// set the status of that failure.
	if c.Response().StatusCode() == fiber.StatusOK { c.Locals( routedMark , true ) }
	server.setHeaders( c )
	err = c.Next()
	return
}

// setHeaders puts on an answer everything that depends only on its address.
func ( server *Server ) setHeaders( c fiber.Ctx ) {
	what , files := kindOf( c.Path() )
	address := server.settings.Address

	c.Set( fiber.HeaderXContentTypeOptions , "nosniff" )
	c.Set( fiber.HeaderXRobotsTag , "noindex, nofollow" )
	c.Set( fiber.HeaderReferrerPolicy , "no-referrer" )
	// One year, and not for other names: the domain is shared with other apps.
	if server.settings.HTTPS { c.Set( fiber.HeaderStrictTransportSecurity , "max-age=31536000" ) }

	switch what {
	case kindShellPage:
		c.Set( fiber.HeaderContentSecurityPolicy , shellPolicy( address ) )
		c.Set( fiber.HeaderPermissionsPolicy , "camera=(), microphone=(), geolocation=(), payment=(), usb=()" )
	case kindPageFile:
		c.Set( fiber.HeaderContentSecurityPolicy , pagePolicy( address , files ) )
	default:
		// None of these is a page. If one is opened as if it were, it can do
		// nothing.
		c.Set( fiber.HeaderContentSecurityPolicy , "default-src 'none'; frame-ancestors 'none'" )
	}

	if what != kindPageFile { c.Set( fiber.HeaderXFrameOptions , "DENY" ) }

	// A locked page has no origin of its own, so to the browser even its own
	// files come from another site.
	if what == kindPageFile || what == kindLibrary {
		c.Set( fiber.HeaderAccessControlAllowOrigin , "*" )
		c.Set( "Cross-Origin-Resource-Policy" , "cross-origin" )
	} else {
		c.Set( "Cross-Origin-Resource-Policy" , "same-origin" )
	}

	switch what {
	case kindPageFile , kindLibrary , kindShellFile:
		c.Set( fiber.HeaderCacheControl , "private, no-cache" )
	default:
		c.Set( fiber.HeaderCacheControl , "private, no-store" )
	}
}

func shellPolicy( address string ) ( policy string ) {
	policy = strings.Join( []string{
		"default-src 'none'",
		"script-src 'self'",
		"style-src 'self'",
		"img-src 'self' data: blob:",
		"font-src 'self'",
		"connect-src 'self'",
		"frame-src " + address,
		"frame-ancestors 'none'",
		"form-action 'none'",
		"base-uri 'none'",
	} , "; " )
	return
}

// pagePolicy locks a page by header as well as by its frame's attribute, so its
// file is locked too when someone opens its address directly.
func pagePolicy( address string , files string ) ( policy string ) {
	own := address + files
	library := address + libraryPrefix
	policy = strings.Join( []string{
		"sandbox allow-scripts allow-forms allow-modals",
		"default-src 'none'",
		"script-src " + own + " " + library,
		"style-src " + own + " " + library,
		"img-src " + own + " " + library + " data: blob:",
		"media-src " + own + " blob:",
		"font-src " + own + " " + library,
		"connect-src " + own,
		"worker-src blob:",
		"form-action 'none'",
		"base-uri 'none'",
		"frame-ancestors " + address,
	} , "; " )
	return
}
