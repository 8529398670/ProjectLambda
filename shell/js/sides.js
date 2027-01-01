// One view of linked instances. A page is open in one of them, and has a side for each other one: a page
// too, with a key, collections and an account of its own, which has everything else from the first.
// What the page asks for goes to the side where it is, and what can be in all of them is put together.
const Sides = {
	// How much is remembered of what is on which side.
	MOST_KNOWN: 20_000,
	// What a side says that is not linked any more, or cannot be opened here. The others go on without it.
	GONE: new Set( [ "key_expired" , "not_allowed" , "not_listed" , "not_found" , "other_account" , "docs_closed" , "read_only" ] ),
	// Only one that somebody chose can be there twice.
	MADE: /^[\da-f]{8}(-[\da-f]{4}){3}-[\da-f]{12}$/,

	// Which function gives the answer to a verb. Every other one is for the instance that is open.
	VERBS: {
		"docs.get": "get",
		"docs.list": "list",
		"docs.query": "query",
		"docs.trash": "trash",
		"docs.copies": "ofDoc",
		"docs.restore": "ofDoc",
		"docs.go_back": "ofDoc",
		"docs.purge": "purge",
		"docs.create": "change",
		"docs.set": "change",
		"docs.replace": "change",
		"docs.remove": "change",
		"docs.delete": "change",
		"docs.add_to_number": "change",
		"docs.add_to_list": "change",
		"docs.remove_from_list": "change",
		"docs.batch": "batch",
		"docs.access": "ofDoc",
		"docs.share": "ofDoc",
		"docs.leave": "ofDoc",
		"docs.give": "ofDoc",
		"docs.put_in_group": "putInGroup",
		"files.put": "ofDoc",
		"files.list": "ofDoc",
		"files.get": "ofFile",
		"files.rename": "ofFile",
		"files.delete": "ofFile",
		"files.restore": "ofFile",
		"files.purge": "ofFile",
		"files.trash": "filesInTrash",
		"groups.list": "groups",
		"groups.members": "ofGroup",
		"groups.change": "ofGroup",
		"groups.leave": "ofGroup",
		"groups.rename": "ofGroup",
		"groups.delete": "ofGroup",
		"groups.create": "here",
		"people.find": "here",
		"links.make": "ofEither",
		"links.list": "here",
		"links.stop": "here",
		"boxes.make": "here",
		"boxes.list": "here",
		"boxes.close": "here",
		"entries.add": "here",
		"entries.list": "here",
		"entries.delete": "here",
		"page.share": "ofDoc",
		"page.groups": "ofEither",
		"page.copies": "ofEither",
		"channels.open": "ofEither",
		"channels.close": "ofPlace",
		"channels.send": "ofPlace",
		"lambdas.call": "call",
		"lambdas.start": "call",
		"lambdas.status": "ofJob",
		"lambdas.result": "ofJob",
		"lambdas.cancel": "ofJob",
		"lambdas.log": "ofJob",
		"lambdas.follow": "ofJob",
		"lambdas.jobs": "jobs",
		"people.me": "here",
		"schedules.save": "here",
		"schedules.list": "here",
		"schedules.run": "here",
		"schedules.pause": "here",
		"schedules.resume": "here",
		"schedules.delete": "here",
	},

	// The sides of a page.

	all: ( page ) => [ page , ...page.sides ?? [] ],

	mainOf: ( page ) => page.main ?? page,

	make( page , one ) {
		const side = Object.assign( Object.create( page ) , {
			main: page,
			sides: [],
			instance: one.instance,
			me: one.me,
			saved: new Map(),
			waiting: 0,
			renewing: null,
			saidClosed: false,
			wasHeard: false,
			takesOthers: false,
			at: {},
			lists: {},
		});
		side.askKey = () => this.askKey( side );
		this.give( side , one );
		return side;
	},

	give( side , one ) {
		Object.assign( side , { offline: one.offline , opens: one.opens } );
		// One that this browser kept has no key.
		Page.takeKey( side , { ...one , key: one.key ?? null , key_ends: one.key_ends ?? "" } );
	},

	// askKey opens the page again, because that is how the keys of all sides are given.
	async askKey( side ) {
		const page = side.main;
		const envelope = await Page.ask( page.start || "/" , page.me.id );
		if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
		Page.isFor( envelope.result , page.me.id );
		const given = envelope.result.sides ?? [];
		this.take( page , given );
		const found = given.find( ( one ) => this.isSame( side , one ) );
		if ( !found ) throw Docs.failure( 401 , "key_expired" , "This instance is not linked any more." );
		return found;
	},

	isSame: ( side , { instance , me } ) => side.instance.id === instance.id && side.me.id === me.id,

	// take has a page reach what the host says now. Links can begin and end while it is open.
	take( page , given = [] ) {
		const before = page.sides ?? [];
		page.sides = given.map( ( one ) => {
			const had = before.find( ( side ) => this.isSame( side , one ) );
			if ( had ) this.give( had , one );
			return had ?? this.make( page , one );
		});
		page.known ??= new Map();
		const gone = before.filter( ( side ) => !page.sides.includes( side ) );
		const fresh = page.sides.filter( ( side ) => !before.includes( side ) );
		for ( const [ key , side ] of page.known ) if ( gone.includes( side ) ) page.known.delete( key );
		if ( page !== Live.page ) return;
		for ( const side of gone ) Live.leaveSide( side );
		for ( const side of fresh ) Live.beside( side );
		if ( gone.length + fresh.length > 0 ) Live.othersThan( page , new Set( [ ...gone , ...fresh ].flatMap( ( { collections } ) => collections.map( ( { name } ) => name ) ) ) );
	},

	// Where things are.

	note( page , kind , id , side ) {
		const key = `${kind} ${id}`;
		page.known.delete( key );
		page.known.set( key , side );
		if ( page.known.size > this.MOST_KNOWN ) page.known.delete( page.known.keys().next().value );
	},

	knownOf: ( page , kind , id ) => page.known.get( `${kind} ${id}` ),

	// having gives the sides that have a collection, the one that is open first.
	having( page , name ) {
		return this.all( page ).filter( ( { collections } ) => collections.some( ( one ) => one.name === name ) );
	},

	isLost: ( { error } ) => Boolean( error ) && Away.isLost( new HostError( 0 , error ) ),

	// find gives the side that a doc is on, or null. With the same ID on both it is the one of the
	// instance that is open.
	async find( page , collection , id ) {
		const known = this.knownOf( page , collection , id );
		if ( known ) return known;
		const on = this.having( page , collection );
		if ( on.length < 2 || typeof id !== "string" ) return on[ 0 ] ?? null;
		let lost = null;
		for ( const side of on ) {
			const answer = await Page.give( side , { verb: "docs.get" , input: { collection , id } } );
			if ( !answer.error ) {
				this.note( page , collection , id , side );
				return side;
			}
			if ( this.isLost( answer ) ) lost ??= answer;
			else if ( !this.GONE.has( answer.error.code ) ) throw new HostError( answer.status , answer.error );
		}
		// It can be there, and a change must not make another one here.
		if ( lost ) throw new HostError( lost.status , lost.error );
		return null;
	},

	async findGroup( page , group ) {
		if ( typeof group !== "string" ) return null;
		if ( this.knownOf( page , "group" , group ) ) return this.knownOf( page , "group" , group );
		for ( const side of this.all( page ) ) {
			const answer = await Page.give( side , { verb: "groups.list" , input: {} } );
			if ( answer.error && side === page ) throw new HostError( answer.status , answer.error );
			for ( const { id } of answer.result?.items ?? [] ) this.note( page , "group" , id , side );
			// A name counts for the instance that is open first.
			if ( answer.result?.items.some( ( { id , name } ) => id === group || name === group ) ) return side;
		}
		return null;
	},

	// one gives the only side of several things. What is nowhere yet goes with the rest.
	one( page , sides ) {
		const found = new Set( sides.filter( Boolean ) );
		if ( found.size > 1 ) throw Docs.failure( 400 , "two_instances" , "This is about two instances at once. Do it for each of them by itself." );
		return [ ...found ][ 0 ] ?? page;
	},

	tag( side , item ) {
		return item && { ...item , instance: side.instance.short_name };
	},

	// Answers.

	// here is for what is about the instance that is open, unless the page names another one.
	here: ( page , _ , ask ) => ask( page ),

	// What a list or a query names to have the docs of every side, also those with the same ID.
	EVERY: "*",

	// named gives the side that a request names with `instance`, or undefined if it names none.
	named( page , input ) {
		const name = Fields.isObject( input ) ? input.instance ?? null : null;
		if ( name === null ) return undefined;
		if ( name === this.EVERY ) return page.sides.length === 0 || page.past ? page : undefined;
		const found = this.all( page ).find( ( { instance } ) => instance && ( instance.short_name === name || instance.id === name ) );
		if ( !found ) throw Docs.failure( 404 , "no_instance" , "This page reaches no such instance." );
		return found;
	},

	// answer gives the envelope for a request of a page, or null if that is for the instance that is
	// open. While the page shows how something was, it is only about that one.
	async answer( page , message , tell , signal ) {
		const { verb } = message;
		const work = Object.hasOwn( this.VERBS , verb ) ? this.VERBS[ verb ] : null;
		if ( !work ) return null;
		try {
			const side = this.named( page , message.input );
			if ( side === undefined && ( page.sides.length === 0 || page.past ) ) return null;
			if ( !Fields.isObject( message.input ) ) return null;
			if ( side && side !== page && page.past ) throw Docs.failure( 409 , "in_the_past" , Text.get( "history.in_the_past" ) );
			const { instance , ...input } = message.input;
			const ask = async ( on , given = input ) => this.seen( page , on , verb , given , await Page.give( on , { ...message , input: given } , tell , signal ) , Boolean( side ) );
			return side ? await ask( side ) : await this[ work ]( page , input , ask , verb , instance === this.EVERY );
		} catch ( error ) {
			return Docs.failed( page , error , true );
		}
	},

	// seen remembers where the things of an answer are, and says so to the page. A doc of an instance that
	// was named is not remembered, because the same ID without a name can mean another one.
	seen( page , side , verb , input , answer , isNamed ) {
		const { result } = answer;
		if ( answer.job ) this.note( page , "job" , answer.job , side );
		if ( !result ) return answer;
		if ( verb === "lambdas.start" && result.id ) this.note( page , "job" , result.id , side );
		if ( verb === "lambdas.jobs" ) for ( const { id } of result.items ?? [] ) this.note( page , "job" , id , side );
		if ( verb === "channels.open" ) this.note( page , "place" , result.place , side );
		if ( verb === "files.put" ) this.note( page , "file" , result.id , side );
		if ( verb === "files.list" || verb === "files.trash" ) for ( const { id } of result.items ) this.note( page , "file" , id , side );
		if ( verb === "groups.list" ) {
			for ( const { id } of result.items ) this.note( page , "group" , id , side );
			return { ...answer , result: { ...result , items: result.items.map( ( one ) => this.tag( side , one ) ) } };
		}
		if ( !isNamed && Docs.CHANGES.has( verb ) && typeof result.id === "string" ) this.note( page , input.collection , result.id , side );
		if ( !Docs.READS.has( verb ) ) return answer;
		if ( !result.items ) return { ...answer , result: this.tag( side , result ) };
		return { ...answer , result: { ...result , items: result.items.map( ( one ) => this.tag( side , one ) ) } };
	},

	noteAll( page , collection , side , items ) {
		for ( const { id } of items ) this.note( page , collection , id , side );
	},

	// tries asks one side after the other until one has it. Nothing is done where it is not.
	async tries( page , on , ask ) {
		let answer = null;
		for ( const side of on ) {
			const now = await ask( side );
			if ( !now.error || now.error.code !== "not_found" && !( side !== on[ 0 ] && this.GONE.has( now.error.code ) ) ) return now;
			answer ??= now;
		}
		return answer;
	},

	// known gives the sides with the one first where something was the last time.
	knownFirst( page , kind , id , on = this.all( page ) ) {
		const known = this.knownOf( page , kind , id );
		return known ? [ known , ...on.filter( ( side ) => side !== known ) ] : on;
	},

	async get( page , input , ask ) {
		const { collection , id , ids } = input;
		const on = this.having( page , collection );
		if ( on.length < 2 ) return ask( on[ 0 ] ?? page );
		if ( ( ids ?? null ) === null ) {
			let own = null;
			for ( const side of this.knownFirst( page , collection , id , on ) ) {
				const answer = await ask( side );
				if ( side === page ) own = answer;
				if ( !answer.error ) this.note( page , collection , id , side );
				if ( !answer.error || side === page && answer.error.code !== "not_found" ) return answer;
				if ( this.isLost( answer ) ) return answer;
			}
			page.known.delete( `${collection} ${id}` );
			return own ?? ask( page );
		}
		const first = await ask( page );
		if ( first.error ) return first;
		this.noteAll( page , collection , page , first.result.items );
		const items = [ ...first.result.items ];
		let { missing } = first.result;
		for ( const side of on.slice( 1 ) ) {
			if ( missing.length === 0 ) break;
			const answer = await ask( side , { ...input , ids: missing } );
			if ( answer.error && this.GONE.has( answer.error.code ) ) continue;
			if ( answer.error ) return answer;
			this.noteAll( page , collection , side , answer.result.items );
			items.push( ...answer.result.items );
			( { missing } = answer.result );
		}
		const order = new Map( ids.map( ( one , at ) => [ one , at ] ) );
		items.sort( ( one , other ) => order.get( one.id ) - order.get( other.id ) );
		return { ...first , result: { ...first.result , items , missing } };
	},

	// gather asks every side for a part of what a page looks at. It gives { first , parts }: the answer of
	// the instance that is open, and what each side has.
	async gather( page , on , ask , input ) {
		const answers = await Promise.all( on.map( ( side ) => ask( side , input ) ) );
		const [ first ] = answers;
		if ( first.error ) return { first };
		const parts = [];
		let isWhole = true;
		for ( const [ at , answer ] of answers.entries() ) {
			if ( !answer.error ) parts.push( { side: on[ at ] , result: answer.result } );
			else if ( first.result.offline && this.isLost( answer ) ) isWhole = false;
			else if ( !this.GONE.has( answer.error.code ) ) return { first: answer };
		}
		const isOffline = parts.some( ( { result } ) => result.offline );
		const more = isOffline ? { offline: true , complete: isWhole && parts.every( ( { result } ) => result.complete !== false ) } : {};
		return { first , parts , more };
	},

	// own leaves out docs of other sides whose ID is one of the instance that is open too. The page gets
	// them only if it names the instance, or every one.
	async own( page , collection , items , isEvery ) {
		const asked = [ ...new Set( items.filter( ( { side , item } ) => side !== page && !this.MADE.test( item.id ) ).map( ( { item } ) => item.id ) ) ];
		const here = new Set( items.filter( ( { side } ) => side === page ).map( ( { item } ) => item.id ) );
		const left = asked.filter( ( id ) => !here.has( id ) );
		while ( left.length > 0 ) {
			const answer = await Page.give( page , { verb: "docs.get" , input: { collection , ids: left.splice( 0 , Docs.MOST ) } } );
			if ( answer.error ) throw new HostError( answer.status , answer.error );
			for ( const { id } of answer.result.items ) here.add( id );
		}
		const shown = items.filter( ( { side , item } ) => side === page || !here.has( item.id ) );
		for ( const { side , item } of shown ) this.note( page , collection , item.id , side );
		return ( isEvery ? items : shown ).map( ( { item } ) => item );
	},

	// A cursor is a place in the order, so the same one counts on every side.
	async list( page , input , ask , _ , isEvery ) {
		const on = this.having( page , input.collection );
		if ( on.length < 2 || on[ 0 ] !== page ) return ask( page );
		const { first , parts , more } = await this.gather( page , on , ask , input );
		if ( !parts ) return first;
		const items = parts.flatMap( ( { side , result } ) => result.items.map( ( item ) => ( { side , item } ) ) );
		items.sort( ( one , other ) => Fields.compareTexts( one.item.uuid , other.item.uuid ) );
		const shown = items.slice( 0 , input.limit ?? Docs.USUAL );
		const isMore = items.length > shown.length || parts.some( ( { result } ) => result.next );
		return { ...first , result: { ...first.result , ...more , items: await this.own( page , input.collection , shown , isEvery ) , next: isMore ? shown.at( -1 ).item.uuid : "" } };
	},

	async query( page , input , ask , _ , isEvery ) {
		const on = this.having( page , input.collection );
		if ( on.length < 2 || on[ 0 ] !== page ) return ask( page );
		// What it is sorted by has to be there.
		const { fields , ...rest } = input;
		const chosen = Fields.chosen( Docs.read( { fields: fields ?? null } ) );
		const wanted = ( input.totals ?? null ) === null ? rest : { ...rest , totals: this.askTotals( input.totals ) };
		const { first , parts , more } = await this.gather( page , on , ask , wanted );
		if ( !parts ) return first;
		const { text } = page.collections.find( ( { name } ) => name === input.collection );
		const query = Query.read( Docs.read( input ) , text.map( ( path ) => Fields.path( path , "search" ) ) );
		const places = parts.flatMap( ( { side , result } ) => result.items.map( ( item ) => Query.place( query , { uuid: item.uuid , data: Docs.read( item.data ) , side , item } ) ) );
		places.sort( ( one , other ) => Query.comparePlaces( query , one , other ) );
		const shown = places.slice( 0 , query.limit );
		const isMore = places.length > shown.length || parts.some( ( { result } ) => result.next );
		const items = await this.own( page , input.collection , shown.map( ( { doc } ) => doc ) , isEvery );
		const result = {
			...first.result,
			...more,
			items: chosen ? items.map( ( item ) => ( { ...item , data: Fields.pick( item.data , chosen ) } ) ) : items,
			next: isMore && shown.length > 0 ? Query.cursor( query , shown.at( -1 ) ) : "",
		};
		if ( query.count ) result.count = parts.reduce( ( sum , one ) => sum + one.result.count , 0 );
		if ( query.totals ) result.totals = this.addTotals( query.totals , parts.map( ( one ) => one.result.totals ) );
		return { ...first , result };
	},

	// askTotals asks for the sum where an average is wanted, which two averages do not give.
	askTotals( totals ) {
		if ( !Fields.isObject( totals ) || !Array.isArray( totals.values ) ) return totals;
		return { ...totals , values: totals.values.map( ( one ) => Array.isArray( one?.give ) && one.give.includes( "average" ) && !one.give.includes( "sum" ) ? { ...one , give: [ ...one.give , "sum" ] } : one ) };
	},

	addTotals( { values } , all ) {
		const groups = new Map();
		for ( const { group , count , values: numbers } of all.flat() ) {
			const place = JSON.stringify( group );
			const had = groups.get( place ) ?? { key: group , count: 0 , numbers: values.map( () => ( { count: 0 , sum: 0 } ) ) };
			groups.set( place , had );
			had.count += count;
			for ( const [ at , one ] of numbers.entries() ) this.addNumbers( had.numbers[ at ] , one );
		}
		if ( groups.size > Query.mostGroups ) throw Query.tooMany();
		return Query.sortGroups( [ ...groups.values() ] ).map( ( { key , count , numbers } ) => ( { group: key , count , values: values.map( ( { name , give } , at ) => Query.showNumbers( name , give , numbers[ at ] , count ) ) } ) );
	},

	addNumbers( into , { count , sum = 0 , smallest = null , largest = null } ) {
		if ( count === 0 ) return;
		into.count += count;
		// One that is not finite is null, and so is what comes of it.
		into.sum += sum ?? NaN;
		if ( smallest !== null ) into.smallest = Math.min( into.smallest ?? smallest , smallest );
		if ( largest !== null ) into.largest = Math.max( into.largest ?? largest , largest );
	},

	// trash gives that of one side after the other. Its cursor says which one is next.
	async trash( page , input , ask ) {
		const on = this.having( page , input.collection );
		if ( on.length < 2 ) return ask( page );
		const [ , number = "0" , cursor = input.cursor ] = /^(\d+) (.*)$/.exec( input.cursor ?? "" ) ?? [];
		const at = Number( number );
		if ( !on[ at ] ) throw Fields.wrong( "cursor" , "That cursor is not good." );
		const answer = await ask( on[ at ] , { ...input , cursor: cursor || undefined } );
		const isGone = answer.error && at > 0 && this.GONE.has( answer.error.code );
		if ( answer.error && !isGone ) return answer;
		const result = isGone ? { items: [] , next: "" } : answer.result;
		for ( const { id } of result.items ) if ( !this.knownOf( page , "trash" , `${input.collection} ${id}` ) ) this.note( page , "trash" , `${input.collection} ${id}` , on[ at ] );
		const next = result.next ? `${at} ${result.next}` : on[ at + 1 ] ? `${at + 1} ` : "";
		return { status: 200 , request_id: answer.request_id , result: { ...result , next } };
	},

	async purge( page , input , ask ) {
		const on = this.having( page , input.collection );
		if ( on.length < 2 ) return ask( page );
		if ( ( input.id ?? null ) !== null ) return this.ofDoc( page , input , ask , "docs.purge" );
		const first = await ask( page );
		if ( first.error || first.result.more ) return first;
		for ( const side of on.slice( 1 ) ) {
			const answer = await ask( side );
			if ( !answer.error && answer.result.more ) return answer;
			if ( answer.error && !this.GONE.has( answer.error.code ) ) return answer;
		}
		return first;
	},

	// ofDoc is for what is about one doc, which can be in the trash.
	async ofDoc( page , input , ask , verb ) {
		const { collection } = input;
		const id = verb.startsWith( "files." ) ? input.doc : input.id;
		const on = this.having( page , collection );
		if ( on.length < 2 ) return ask( on[ 0 ] ?? page );
		if ( verb === "docs.restore" || verb === "docs.purge" ) return this.tries( page , this.knownFirst( page , "trash" , `${collection} ${id}` , on ) , ask );
		if ( verb === "docs.copies" || verb === "docs.go_back" ) return this.tries( page , this.knownFirst( page , collection , id , on ) , ask );
		return ask( await this.find( page , collection , id ) ?? page );
	},

	ofFile( page , { file } , ask ) {
		return this.tries( page , this.knownFirst( page , "file" , file ) , ask );
	},

	async filesInTrash( page , input , ask ) {
		return this.together( this.having( page , input.collection ) , page , ask );
	},

	groups( page , input , ask ) {
		return this.together( this.all( page ) , page , ask );
	},

	// together puts lists one after the other.
	async together( on , page , ask ) {
		const first = await ask( page );
		if ( first.error ) return first;
		const items = [ ...first.result.items ];
		for ( const side of on.filter( ( one ) => one !== page ) ) {
			const answer = await ask( side );
			if ( !answer.error ) items.push( ...answer.result.items );
			else if ( !this.GONE.has( answer.error.code ) ) return answer;
		}
		return { ...first , result: { ...first.result , items } };
	},

	async ofGroup( page , { id } , ask ) {
		return ask( await this.findGroup( page , id ) ?? page );
	},

	// ofEither is for what is about a doc or a group.
	async ofEither( page , input , ask , verb ) {
		const group = verb === "page.groups" ? input.id : input.group;
		if ( ( group ?? null ) !== null ) return ask( await this.findGroup( page , group ) ?? page );
		if ( typeof input.collection === "string" && ( input.id ?? null ) !== null ) return ask( await this.find( page , input.collection , input.id ) ?? page );
		return ask( page );
	},

	// Changes.

	// placeOf gives where a change goes, or null if nothing says it. A new doc goes to the instance
	// of the group that it names.
	async placeOf( page , verb , input ) {
		if ( !Fields.isObject( input ) ) return null;
		const named = this.named( page , input );
		if ( named ) return named;
		if ( verb !== "docs.create" && ( input.id ?? null ) !== null ) {
			const found = await this.find( page , input.collection , input.id );
			if ( found ) return found;
		}
		const shared = Array.isArray( input.share ) ? input.share.map( ( one ) => one?.group ) : [];
		const groups = [ input.group , ...shared ].filter( ( group ) => typeof group === "string" );
		return groups.length === 0 ? null : this.one( page , await Promise.all( groups.map( ( group ) => this.findGroup( page , group ) ) ) );
	},

	async change( page , input , ask , verb ) {
		return ask( await this.placeOf( page , verb , input ) ?? page );
	},

	async batch( page , input , ask ) {
		if ( !Array.isArray( input.changes ) ) return ask( page );
		const places = [];
		const made = new Map();
		for ( const change of input.changes ) {
			const about = Fields.isObject( change?.input ) ? change.input : {};
			const key = `${about.collection} ${about.id}`;
			// A later change of the same batch can be about a doc that it makes.
			const place = made.get( key ) ?? await this.placeOf( page , change?.verb , about ) ?? page;
			if ( typeof about.id === "string" ) made.set( key , place );
			places.push( place );
		}
		const side = this.one( page , places );
		const changes = input.changes.map( ( change ) => {
			if ( !Fields.isObject( change?.input ) ) return change;
			const { instance: _ , ...rest } = change.input;
			return { ...change , input: rest };
		});
		const answer = await ask( side , { ...input , changes } );
		for ( const [ at , one ] of ( answer.result?.results ?? [] ).entries() ) if ( typeof one?.id === "string" && ( input.changes[ at ].input.instance ?? null ) === null ) this.note( page , input.changes[ at ].input.collection , one.id , side );
		return answer;
	},

	async putInGroup( page , input , ask ) {
		const ids = Array.isArray( input.ids ) ? input.ids : [];
		const places = [ await this.findGroup( page , input.group ) ];
		for ( const id of ids ) places.push( await this.find( page , input.collection , id ) );
		return ask( this.one( page , places ) );
	},

	// Lambdas.

	// call runs one where the docs are that it is for.
	async call( page , input , ask ) {
		const places = [];
		const parts = Array.isArray( input.docs ) ? input.docs : [];
		for ( const part of parts.filter( ( one ) => Fields.isObject( one ) ) ) {
			const named = this.named( page , part );
			if ( named ) places.push( named );
			else for ( const id of Array.isArray( part.ids ) ? part.ids : [] ) places.push( await this.find( page , part.collection , id ) );
		}
		if ( Fields.isObject( input.into ) ) places.push( this.named( page , input.into ) ?? await this.find( page , input.into.collection , input.into.doc ) );
		const side = this.one( page , places );
		if ( side !== page && !side.opens ) throw Docs.failure( 403 , "not_allowed" , "The app does not open in the instance of these docs, so its lambdas do not run there." );
		const without = ( part ) => {
			if ( !Fields.isObject( part ) ) return part;
			const { instance: _ , ...rest } = part;
			return rest;
		};
		return ask( side , { ...input , ...Array.isArray( input.docs ) && { docs: input.docs.map( without ) } , ...input.into && { into: without( input.into ) } } );
	},

	ofJob( page , { id } , ask ) {
		return ask( this.knownOf( page , "job" , id ) ?? page );
	},

	async jobs( page , { doc } , ask ) {
		return ask( Fields.isObject( doc ) ? await this.find( page , doc.collection , doc.id ) ?? page : page );
	},

	ofPlace( page , { place } , ask ) {
		return ask( this.knownOf( page , "place" , place ) ?? page );
	},
};
