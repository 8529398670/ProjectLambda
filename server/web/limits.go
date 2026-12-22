package web

import (
	netip "net/netip"
	strconv "strconv"
	sync "sync"
	time "time"

	fiber "github.com/gofiber/fiber/v3"
)

const (
	limitWindow = time.Minute
	// generalLimit is how many requests a minute one visitor address gets.
	generalLimit = 600
)

// Limits counts requests per visitor address, in memory. One process answers
// everything, so nothing has to be shared.
type Limits struct {
	lock    sync.Mutex
	counts  map[string]*count
	cleaned time.Time
	now     func() time.Time
}

type count struct {
	started time.Time
	used    int
}

func NewLimits() ( limits *Limits ) {
	limits = &Limits{ counts: map[string]*count{} , now: time.Now }
	return
}

// Take uses up one request of a visitor's budget. When there is none left, wait
// is how long until there is, and otherwise it is 0.
func ( limits *Limits ) Take( budget string , visitor string , most int ) ( wait time.Duration ) {
	limits.lock.Lock()
	defer limits.lock.Unlock()
	now := limits.now()
	limits.clean( now )
	key := budget + " " + visitor
	current := limits.counts[ key ]
	if current == nil || now.Sub( current.started ) >= limitWindow {
		current = &count{ started: now }
		limits.counts[ key ] = current
	}
	if current.used >= most {
		wait = limitWindow - now.Sub( current.started )
		return
	}
	current.used++
	return
}

// clean forgets visitors whose minute is over, once a minute.
func ( limits *Limits ) clean( now time.Time ) {
	if now.Sub( limits.cleaned ) < limitWindow { return }
	limits.cleaned = now
	for key , current := range limits.counts {
		if now.Sub( current.started ) >= limitWindow { delete( limits.counts , key ) }
	}
}

func ( server *Server ) limited( c fiber.Ctx ) ( err error ) {
	wait := server.limits.Take( "general" , visitor( c ) , generalLimit )
	if wait > 0 {
		c.Set( fiber.HeaderRetryAfter , strconv.Itoa( wholeSeconds( wait ) ) )
		err = fiber.ErrTooManyRequests
		return
	}
	err = c.Next()
	return
}

// wholeSeconds rounds up, so that waiting that long is always enough.
func wholeSeconds( wait time.Duration ) ( seconds int ) {
	seconds = int( ( wait + time.Second - 1 ) / time.Second )
	return
}

// visitor is who a request is counted for: an IPv4 address, or the /64 of an
// IPv6 one. A home gets a whole /64, so counting single addresses would give it
// as many budgets as it likes.
func visitor( c fiber.Ctx ) ( result string ) {
	result = visitorOf( c.IP() )
	return
}

func visitorOf( ip string ) ( result string ) {
	result = ip
	address , err := netip.ParseAddr( ip )
	if err != nil { return }
	address = address.Unmap().WithZone( "" )
	result = address.String()
	if address.Is4() { return }
	if network , network_err := address.Prefix( 64 ); network_err == nil { result = network.String() }
	return
}
