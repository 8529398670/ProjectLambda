package config

import (
	fmt "fmt"
	strconv "strconv"
	strings "strings"
	time "time"

	yaml "gopkg.in/yaml.v3"
)

// Problem is something about the settings file, with the line it is on. Line is
// 0 when there is no line to point at, such as for a key that is missing.
type Problem struct {
	Line    int
	Message string
}

func ( problem Problem ) String() ( text string ) {
	text = problem.Message
	if problem.Line > 0 { text = fmt.Sprintf( "line %d: %s" , problem.Line , problem.Message ) }
	return
}

// reader walks the file and collects everything wrong with it, so that one
// start names every mistake and not just the first.
type reader struct {
	problems []Problem
	warnings []Problem
}

func ( r *reader ) wrong( line int , format string , values ...any ) {
	r.problems = append( r.problems , Problem{ Line: line , Message: fmt.Sprintf( format , values... ) } )
}

// section is one level of the file: its keys, and which of them were read.
type section struct {
	reader *reader
	path   string
	order  []*yaml.Node
	values map[string]*yaml.Node
	read   map[string]bool
}

// open reads a node as a section. A missing or empty one has no keys, so
// everything in it gets its default.
func ( r *reader ) open( path string , node *yaml.Node ) ( result *section ) {
	result = &section{ reader: r , path: path , values: map[string]*yaml.Node{} , read: map[string]bool{} }
	node = follow( node )
	if empty( node ) { return }
	if node.Kind != yaml.MappingNode {
		name := path
		if name == "" { name = "the file" }
		r.wrong( node.Line , "%s must have keys and values under it" , name )
		return
	}
	for index := 0; index + 1 < len( node.Content ); index += 2 {
		key , value := node.Content[ index ] , node.Content[ index + 1 ]
		if _ , twice := result.values[ key.Value ]; twice {
			r.wrong( key.Line , "%s is there twice" , result.name( key.Value ) )
			continue
		}
		result.order = append( result.order , key )
		result.values[ key.Value ] = value
	}
	return
}

// follow goes from a YAML alias to what it stands for.
func follow( node *yaml.Node ) ( result *yaml.Node ) {
	result = node
	if node != nil && node.Kind == yaml.AliasNode { result = node.Alias }
	return
}

func empty( node *yaml.Node ) ( result bool ) {
	result = node == nil || node.Kind == 0 || node.Tag == "!!null"
	return
}

func ( s *section ) name( key string ) ( result string ) {
	result = key
	if s.path != "" { result = s.path + "." + key }
	return
}

// take gives a key's node and marks it as read. It is nil when the key is
// missing or has no value.
func ( s *section ) take( key string ) ( node *yaml.Node ) {
	s.read[ key ] = true
	node = follow( s.values[ key ] )
	if empty( node ) { node = nil }
	return
}

func ( s *section ) child( key string ) ( result *section ) {
	result = s.reader.open( s.name( key ) , s.take( key ) )
	return
}

// line is where a key's value is, for a check made after it was read. A key
// that is not in the file is at line 0.
func ( s *section ) line( key string ) ( result int ) {
	if node , found := s.values[ key ]; found { result = node.Line }
	return
}

// finish warns about every key that nothing read.
func ( s *section ) finish() {
	for _ , key := range s.order {
		if s.read[ key.Value ] { continue }
		s.reader.warnings = append( s.reader.warnings , Problem{ Line: key.Line , Message: s.name( key.Value ) + " is not a setting of this host, so it is ignored" } )
	}
}

// scalar gives a key's value as it was written.
func ( s *section ) scalar( key string ) ( value string , found bool ) {
	node := s.take( key )
	if node == nil { return }
	if node.Kind != yaml.ScalarNode {
		s.wrong( key , "must be a single value" )
		return
	}
	value , found = node.Value , true
	return
}

func ( s *section ) wrong( key string , format string , values ...any ) {
	s.reader.wrong( s.line( key ) , "%s %s" , s.name( key ) , fmt.Sprintf( format , values... ) )
}

func ( s *section ) text( key string , fallback string ) ( result string ) {
	result = fallback
	if value , found := s.scalar( key ); found { result = value }
	return
}

func ( s *section ) number( key string , fallback int , least int , most int ) ( result int ) {
	result = fallback
	value , found := s.scalar( key )
	if !found { return }
	number , err := strconv.Atoi( value )
	if err != nil || number < least || number > most {
		s.wrong( key , "must be a whole number from %d to %d, not %q" , least , most , value )
		return
	}
	result = number
	return
}

func ( s *section ) size( key string , fallback int64 , least int64 , most int64 ) ( result int64 ) {
	result = fallback
	value , found := s.scalar( key )
	if !found { return }
	bytes , err := parseSize( value )
	switch {
	case err != nil:
		s.wrong( key , "%v" , err )
	case bytes < least || bytes > most:
		s.wrong( key , "must be from %s to %s, not %q" , sizeText( least ) , sizeText( most ) , value )
	default:
		result = bytes
	}
	return
}

func ( s *section ) duration( key string , fallback time.Duration , least time.Duration , most time.Duration ) ( result time.Duration ) {
	result = fallback
	value , found := s.scalar( key )
	if !found { return }
	length , err := parseTime( value )
	switch {
	case err != nil:
		s.wrong( key , "%v" , err )
	case length < least || length > most:
		s.wrong( key , "must be from %s to %s, not %q" , timeText( least ) , timeText( most ) , value )
	default:
		result = length
	}
	return
}

func ( s *section ) texts( key string , fallback []string ) ( result []string ) {
	result = fallback
	node := s.take( key )
	if node == nil { return }
	if node.Kind != yaml.SequenceNode {
		s.wrong( key , "must be a list, such as [one, two]" )
		return
	}
	result = []string{}
	for _ , item := range node.Content {
		item = follow( item )
		if item.Kind != yaml.ScalarNode || empty( item ) {
			s.wrong( key , "must be a list of single values" )
			return
		}
		result = append( result , item.Value )
	}
	return
}

// sizeText and timeText write a limit the way the file does.
func sizeText( bytes int64 ) ( text string ) {
	text = writeUnits( bytes , sizeUnits )
	return
}

func timeText( length time.Duration ) ( text string ) {
	text = writeUnits( int64( length ) , timeUnits )
	return
}

func writeUnits( value int64 , units []unit ) ( text string ) {
	best := unit{ times: 0 }
	for _ , candidate := range units {
		if value % candidate.times == 0 && candidate.times > best.times { best = candidate }
	}
	text = strings.TrimSpace( strconv.FormatInt( value / max( best.times , 1 ) , 10 ) + best.name )
	return
}
