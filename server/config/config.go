// Package config reads the host's config.yaml and its secret key.
//
// An unknown key is a warning and a wrong value stops the start, each with its
// line number. Nothing reads environment variables.
package config

import (
	bytes "bytes"
	errors "errors"
	fmt "fmt"
	io "io"
	fs "io/fs"
	netip "net/netip"
	os "os"
	filepath "path/filepath"
	regexp "regexp"
	strconv "strconv"
	strings "strings"
	time "time"

	yaml "gopkg.in/yaml.v3"
)

// Settings is the whole config.yaml, checked, with its defaults filled in and
// its paths made absolute.
type Settings struct {
	File       string // config.yaml itself
	SecretFile string
	DataDir    string

	Address string // such as https://lambda.example.com, with no / at the end
	HTTPS   bool   // read from Address, never from a request

	ListenHost     string
	Port           int
	TrustedProxies []string

	Repos  []Repo
	Runner string

	SignInTries int
	LinkLasts   time.Duration

	DocSize   int64
	CallSize  int64
	BatchSize int
	Disk      int64

	Docker Docker
}

// Repo is a folder with pages and lambdas.
type Repo struct {
	Name   string
	Folder string
}

// Docker is what the scripts in docker/ need. The host itself does not use it.
type Docker struct {
	BindAddress string
	Network     string
	Subnet      string
	Gateway     string
	Memory      int64
	CPUs        string
	PIDs        int
}

const (
	kilobyte = int64( 1000 )
	megabyte = 1000 * kilobyte
	gigabyte = 1000 * megabyte
)

// ErrMissing is the answer when there is no config.yaml.
var ErrMissing = errors.New( "there is no config.yaml" )

// Load reads the config.yaml this build uses.
func Load() ( settings *Settings , warnings []Problem , err error ) {
	settings , warnings , err = LoadFile( pinned.ConfigFile )
	return
}

// LoadFile reads one config.yaml. Relative paths in it start at the folder
// above the one it is in, which is the project's own folder. The error names
// every mistake in the file.
func LoadFile( path string ) ( settings *Settings , warnings []Problem , err error ) {
	path , err = filepath.Abs( path )
	if err != nil { return }
	raw , err := os.ReadFile( path )
	if errors.Is( err , fs.ErrNotExist ) {
		err = fmt.Errorf( "%w at %s. Make one with: host config init" , ErrMissing , path )
		return
	}
	if err != nil { return }

	settings , warnings , problems := parse( raw , filepath.Dir( filepath.Dir( path ) ) )
	if len( problems ) > 0 {
		lines := []string{ path + ":" }
		for _ , problem := range problems { lines = append( lines , "  " + problem.String() ) }
		settings , err = nil , errors.New( strings.Join( lines , "\n" ) )
		return
	}
	settings.File = path
	settings.SecretFile = filepath.Join( filepath.Dir( path ) , "secret.key" )
	return
}

// parse checks the text of a config.yaml. root is where relative paths start.
func parse( raw []byte , root string ) ( settings *Settings , warnings []Problem , problems []Problem ) {
	r := &reader{}
	document := yaml.Node{}
	err := yaml.NewDecoder( bytes.NewReader( raw ) ).Decode( &document )
	if err != nil && !errors.Is( err , io.EOF ) {
		problems = []Problem{ { Message: strings.TrimPrefix( err.Error() , "yaml: " ) } }
		return
	}
	content := &document
	if document.Kind == yaml.DocumentNode { content = document.Content[ 0 ] }

	settings = &Settings{ ListenHost: pinned.ListenHost }
	top := r.open( "" , content )

	settings.Address , settings.HTTPS = readAddress( top )

	listen := top.child( "listen" )
	settings.Port = listen.number( "port" , 7363 , 1 , 65535 )
	settings.TrustedProxies = listen.texts( "trusted_proxies" , []string{ "127.0.0.1" , "172.31.27.1" } )
	for _ , proxy := range settings.TrustedProxies {
		if !addressOrRange( proxy ) { listen.wrong( "trusted_proxies" , "must hold IP addresses or ranges such as 172.31.27.0/24, not %q" , proxy ) }
	}
	listen.finish()

	settings.Repos = readRepos( top.child( "repos" ) , root )

	sandboxes := top.child( "sandboxes" )
	settings.Runner = sandboxes.text( "runner" , "process" )
	if settings.Runner != "process" { sandboxes.wrong( "runner" , "must be process, the only runner so far, not %q" , settings.Runner ) }
	sandboxes.finish()

	signing_in := top.child( "signing_in" )
	settings.SignInTries = signing_in.number( "tries" , 60 , 1 , 10000 )
	settings.LinkLasts = signing_in.duration( "link_lasts" , 30 * time.Minute , time.Minute , 30 * 24 * time.Hour )
	signing_in.finish()

	sizes := top.child( "sizes" )
	settings.DocSize = sizes.size( "doc" , megabyte , kilobyte , 100 * megabyte )
	settings.CallSize = sizes.size( "call" , 6 * megabyte , 10 * kilobyte , 100 * megabyte )
	settings.BatchSize = sizes.number( "batch" , 500 , 1 , 10000 )
	if settings.DocSize > settings.CallSize {
		// The line of whichever of the two is in the file.
		r.wrong( max( sizes.line( "doc" ) , sizes.line( "call" ) ) , "sizes.doc must not be larger than sizes.call, or the largest docs could never be sent" )
	}
	sizes.finish()

	settings.Disk = top.size( "disk" , gigabyte , 10 * megabyte , 100000 * gigabyte )

	settings.Docker , settings.DataDir = readDocker( top.child( "docker" ) , root )
	if pinned.DataDir != "" { settings.DataDir = pinned.DataDir }

	top.finish()
	warnings , problems = r.warnings , r.problems
	return
}

var hostName = regexp.MustCompile( `^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]([a-z0-9-]{0,61}[a-z0-9])?$` )
var localAddress = regexp.MustCompile( `^http://(localhost|127\.0\.0\.1)(:([1-9][0-9]{0,4}))?$` )

// readAddress reads the host's one address. It is compared with the Origin
// that a browser sends, so it has to be written exactly as a browser does.
func readAddress( top *section ) ( address string , https bool ) {
	const help = "must be the host's own address, such as https://lambda.example.com, with nothing after the name. Only http://localhost and http://127.0.0.1, for development, can start with http:// and have a port"
	address = strings.ToLower( top.text( "address" , "" ) )
	name , https := strings.CutPrefix( address , "https://" )
	if https {
		if !hostName.MatchString( name ) || len( name ) > 253 { top.wrong( "address" , help ) }
		return
	}
	found := localAddress.FindStringSubmatch( address )
	if found == nil {
		top.wrong( "address" , help )
		return
	}
	if port , _ := strconv.Atoi( found[ 3 ] ); port > 65535 { top.wrong( "address" , help ) }
	// A browser leaves out port 80 in the Origin.
	address = strings.TrimSuffix( address , ":80" )
	return
}

var plainName = regexp.MustCompile( `^[a-z0-9][a-z0-9_-]{0,62}$` )

func readRepos( repos *section , root string ) ( result []Repo ) {
	for _ , key := range repos.order {
		name := key.Value
		repo := repos.child( name )
		folder := repo.text( "folder" , "" )
		switch {
		case !plainName.MatchString( name ):
			repos.reader.wrong( key.Line , "repos.%s: a repo's name has only lowercase letters, digits, - and _" , name )
		case folder == "":
			repos.reader.wrong( key.Line , "repos.%s needs a folder. Repos from an address are not supported yet" , name )
		default:
			result = append( result , Repo{ Name: name , Folder: absolute( root , folder ) } )
		}
		repo.finish()
	}
	return
}

func readDocker( docker *section , root string ) ( result Docker , data_dir string ) {
	result.BindAddress = docker.text( "bind_address" , "127.0.0.1" )
	if _ , err := netip.ParseAddr( result.BindAddress ); err != nil { docker.wrong( "bind_address" , "must be an IP address, not %q" , result.BindAddress ) }

	result.Network = docker.text( "network" , "projectlambda-net" )
	if !plainName.MatchString( result.Network ) { docker.wrong( "network" , "has only lowercase letters, digits, - and _, not %q" , result.Network ) }

	result.Subnet = docker.text( "subnet" , "172.31.27.0/24" )
	result.Gateway = docker.text( "gateway" , "172.31.27.1" )
	subnet , err := netip.ParsePrefix( result.Subnet )
	if err != nil || subnet != subnet.Masked() {
		docker.wrong( "subnet" , "must be a range of addresses such as 172.31.27.0/24, not %q" , result.Subnet )
	} else if gateway , gateway_err := netip.ParseAddr( result.Gateway ); gateway_err != nil || !subnet.Contains( gateway ) {
		docker.wrong( "gateway" , "must be an address inside %s, not %q" , result.Subnet , result.Gateway )
	}

	result.Memory = docker.size( "memory" , 512 * megabyte , 64 * megabyte , 1000 * gigabyte )
	result.CPUs = docker.text( "cpus" , "1" )
	if cpus , cpus_err := strconv.ParseFloat( result.CPUs , 64 ); cpus_err != nil || !( cpus >= 0.1 && cpus <= 1024 ) {
		docker.wrong( "cpus" , "must be a number from 0.1 to 1024, not %q" , result.CPUs )
	}
	result.PIDs = docker.number( "pids" , 128 , 16 , 100000 )
	data_dir = absolute( root , docker.text( "data_dir" , "./data" ) )
	docker.finish()
	return
}

func addressOrRange( text string ) ( result bool ) {
	_ , address_err := netip.ParseAddr( text )
	_ , range_err := netip.ParsePrefix( text )
	result = address_err == nil || range_err == nil
	return
}

func absolute( root string , path string ) ( result string ) {
	result = path
	if !filepath.IsAbs( path ) { result = filepath.Join( root , path ) }
	return
}
