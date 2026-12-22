package web

import (
	fmt "fmt"
	io "io"
	http "net/http"
	time "time"

	fiber "github.com/gofiber/fiber/v3"
)

const healthPath = "/_host/health"

// health says that the host is up. It is only registered once everything the
// host needs is open, so answering at all is the check.
func ( server *Server ) health( c fiber.Ctx ) ( err error ) {
	err = c.SendString( "ok" )
	return
}

// CheckHealth asks the host on this machine whether it is up. It is the
// container's health check, so the image needs no HTTP client.
func CheckHealth( port int ) ( err error ) {
	client := &http.Client{ Timeout: 2 * time.Second }
	answer , err := client.Get( fmt.Sprintf( "http://127.0.0.1:%d%s" , port , healthPath ) )
	if err != nil { return }
	defer answer.Body.Close()
	body , err := io.ReadAll( io.LimitReader( answer.Body , 100 ) )
	if err != nil { return }
	if answer.StatusCode != http.StatusOK || string( body ) != "ok" {
		err = fmt.Errorf( "the host answered %d" , answer.StatusCode )
	}
	return
}
