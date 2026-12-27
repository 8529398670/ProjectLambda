// What the owner picked: how private or how convenient everything is, for the host, for an
// instance and for a person. src/pick/text.rs has the same rules, and tests/alike/picks.json
// checks both.
const Pick = {
	// How many instances and people can have a pick of their own.
	mostOwn: 1000,

	DETAILS: {
		host_access: [ "none" , "chosen" , "all" ],
		key_access: [ "none" , "chosen" , "all" ],
		owner_recovery: [ "off" , "on" ],
		show_recovery: [ "shown" , "hidden" ],
	},

	LEVELS: {
		private: { host_access: "none" , key_access: "none" , owner_recovery: "off" , show_recovery: "shown" },
		balanced: { host_access: "chosen" , key_access: "chosen" , owner_recovery: "on" , show_recovery: "shown" },
		convenient: { host_access: "all" , key_access: "all" , owner_recovery: "on" , show_recovery: "shown" },
	},

	// read gives the pick that a text says, or what is wrong with it as `wrong`.
	read( text ) {
		let pick;
		try { pick = JSON.parse( text ); } catch { return { wrong: "text" }; }
		if ( !this.isPick( pick ) ) return { wrong: "text" };
		const isNumber = ( number ) => number >= 1 && number <= Number.MAX_SAFE_INTEGER;
		if ( !isNumber( pick.number ) || !isNumber( pick.key_number ) ) return { wrong: "number" };
		if ( ( pick.previous !== null ) !== ( pick.number > 1 ) ) return { wrong: "order" };
		if ( pick.instances.length + pick.people.length > this.mostOwn ) return { wrong: "too_many" };
		for ( const all of [ pick.instances , pick.people ] ) {
			if ( new Set( all.map( ( { id } ) => id ) ).size !== all.length ) return { wrong: "twice" };
			if ( all.some( ( own ) => Object.keys( own ).length === 1 ) ) return { wrong: "empty" };
		}
		return { pick };
	},

	isPick( pick ) {
		const fields = [ "number" , "previous" , "key_number" , "host" , "instances" , "people" ];
		return this.isObject( pick )
			&& Object.keys( pick ).length === fields.length
			&& fields.every( ( name ) => Object.hasOwn( pick , name ) )
			&& Number.isInteger( pick.number ) && pick.number >= 0
			&& Number.isInteger( pick.key_number ) && pick.key_number >= 0
			&& ( pick.previous === null || typeof pick.previous === "string" )
			&& this.isObject( pick.host ) && Object.hasOwn( pick.host , "level" ) && this.isPicked( pick.host )
			&& [ pick.instances , pick.people ].every( ( all ) => Array.isArray( all ) && all.every( ( own ) => this.isOwn( own ) ) );
	},

	isObject( value ) {
		return typeof value === "object" && value !== null && !Array.isArray( value );
	},

	isOwn( own ) {
		if ( !this.isObject( own ) ) return false;
		const { id , ...picked } = own;
		return typeof id === "string" && /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test( id ) && this.isPicked( picked );
	},

	isPicked( picked ) {
		return Object.entries( picked ).every( ( [ name , value ] ) => {
			if ( typeof value !== "string" ) return false;
			if ( name === "level" ) return Object.hasOwn( this.LEVELS , value );
			return Object.hasOwn( this.DETAILS , name ) && this.DETAILS[ name ].includes( value );
		} );
	},

	// follows says whether a pick comes right after the one before, of which it also needs the hash.
	follows( pick , before , hash ) {
		if ( !before ) return pick.number === 1;
		return pick.number === before.number + 1 && pick.previous === hash && pick.key_number >= before.key_number;
	},

	// counts gives what counts for somebody in an instance. `person` is their account if it is the
	// owner's. For each detail, the person comes first, then the instance, then the host. The first
	// of them that says anything about it decides. Where the host can open everything, there is
	// nothing left to keep from the owner, so the owner can bring everybody back there.
	counts( pick , instance , person ) {
		if ( !pick ) return { ...this.LEVELS.balanced };
		const places = [ pick.people.find( ( { id } ) => id === person ) , pick.instances.find( ( { id } ) => id === instance ) , pick.host ];
		const said = ( name ) => {
			for ( const place of places ) {
				const value = place?.[ name ] ?? this.LEVELS[ place?.level ]?.[ name ];
				if ( value ) return value;
			}
			return this.LEVELS.balanced[ name ];
		};
		const found = Object.fromEntries( Object.keys( this.DETAILS ).map( ( name ) => [ name , said( name ) ] ) );
		return { ...found , owner_recovery: found.host_access === "all" ? "on" : found.owner_recovery };
	},
};
