package wire

import (
	context "context"
)

// Limits are the sizes a caller has to keep to.
type Limits struct {
	Doc   int64 `json:"doc"`   // bytes
	Call  int64 `json:"call"`  // bytes
	Batch int   `json:"batch"` // changes
}

type description struct {
	Verbs    []string `json:"verbs"`
	Limits   Limits   `json:"limits"`
	Features []string `json:"features"`
}

// RegisterDescribe adds host.describe, which tells a caller what this host can
// do for it.
func RegisterDescribe( registry *Registry , limits Limits ) {
	Register( registry , Verb{ Name: "host.describe" , For: Page | Lambda } , func( _ context.Context , call *Call , _ struct{} ) ( result description , err error ) {
		result = description{ Verbs: registry.Names( call.Caller.Kind ) , Limits: limits , Features: []string{} }
		return
	} )
}
