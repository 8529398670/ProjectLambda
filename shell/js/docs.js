// The doc verbs of a page. Docs that the host cannot open are opened, changed, sealed and
// signed here, and the page notices nothing. What the host can read goes to it as it is,
// once the owner has said that it may.
const Docs = {
	// How many changes and calls of lambdas are not done yet.
	writing: 0,

	READS: new Set( [ "docs.get" , "docs.list" , "docs.query" , "docs.trash" , "docs.copies" ] ),
	// Those that bring an earlier state back.
	BACK: new Set( [ "docs.restore" , "docs.go_back" ] ),
	CHANGES: new Set( [ "docs.create" , "docs.set" , "docs.replace" , "docs.remove" , "docs.delete" , "docs.add_to_number" , "docs.add_to_list" , "docs.remove_from_list" ] ),

	// For how long a change is made again because someone else was faster, and how long it
	// waits at most in between, in milliseconds.
	TRY_FOR: 20_000,
	WAIT: 50,
	// More docs than this are looked up all at once.
	FEW: 20,
	MOST: 500,
	USUAL: 100,
	MOST_OPENED: 10_000,
	// The verbs that run a lambda. The host can do these again.
	CALLS: new Set( [ "lambdas.call" , "lambdas.start" ] ),
	// How many docs a job can be found by.
	MOST_ABOUT: 100,
	// How long after it was signed a lambda can start with a permit, in milliseconds.
	PERMIT_FOR: 24 * 60 * 60 * 1000,

	// What this tab knows of each collection, by UUID.
	copies: new Map(),
	// The same of those that the host can read.
	seens: new Map(),
	// The last change of each doc that this tab is making. The next one waits for it.
	busy: new Map(),

	// How long leaving an app waits for that, in milliseconds.
	SETTLES: 5000,

	// settle waits until nothing is written any more. It does not wait for as many as `others`
	// gives.
	async settle( others = () => 0 ) {
		const end = Date.now() + this.SETTLES;
		while ( this.writing > others() && Date.now() < end ) await new Promise( ( resolve ) => { setTimeout( resolve , this.WAIT ); } );
	},

	// answer gives the envelope for a request of a page.
	async answer( page , request ) {
		const changes = this.READS.has( request.verb ) ? 0 : 1;
		this.writing += changes;
		try {
			const input = this.read( request.input );
			const result = await this[ this.CALLS.has( request.verb ) ? "call" : "run" ]( page , { ...request , input } );
			return "result" in result ? { status: 200 , request_id: Transport.newId() , result: result.result } : result.envelope;
		} catch ( error ) {
			return this.failed( page , error , !changes || this.CALLS.has( request.verb ) );
		} finally {
			this.writing -= changes;
		}
	},

	// failed gives the envelope for something that went wrong.
	failed( page , error , can_repeat ) {
		if ( !( error instanceof HostError ) ) throw error;
		if ( error.code === "docs_closed" ) this.showClosed( page );
		const { status , code , message , source , details , retryAfter } = error;
		return Transport.failed( status , code , message , { source , details , can_repeat , ...retryAfter ? { retry_after: retryAfter } : {} } );
	},

	// read takes an input as the host would read it.
	read( input ) {
		let read;
		try { read = Fields.read( JSON.stringify( input ) ); } catch { read = null; }
		if ( !Fields.isObject( read ) ) throw this.failure( 400 , "bad_request" , "This cannot be written as JSON." );
		return read;
	},

	// With `canWait` false, a change that needs something after it does not wait for the host.
	// So does one with `waits` false, which fails then.
	async run( page , { verb , input , idempotency_key , clash , waits = true , ...act } , canWait = true ) {
		canWait &&= waits;
		act.action_id ??= Transport.newId();
		if ( Object.hasOwn( Sharing.DOCS , verb ) ) return { result: await Sharing.ofDoc( page , verb , input , act ) };
		if ( verb === "docs.create" && ( input.share ?? null ) !== null ) return this.createShared( page , { verb , input , idempotency_key , ...act } );
		if ( this.READS.has( verb ) ) {
			const collection = this.collection( page , input );
			if ( page.past ) return Past.read( page , collection , verb , input );
			if ( await this.isPlain( page , collection ) ) {
				const found = await Waiting.read( page , collection , verb , input , () => this.lookPlain( page , collection , verb , input ) );
				if ( found ) return found;
			}
			return Waiting.read( page , collection , verb , input , async () => ( { result: await this[ verb === "docs.copies" ? "copiesOf" : verb.slice( "docs.".length ) ]( page , collection , input ) } ) );
		}
		// It needs nothing that is in them.
		if ( verb === "docs.purge" ) return { envelope: await Page.send( page , { verb , input , idempotency_key , ...act } ) };
		if ( this.BACK.has( verb ) ) return this.bringBack( page , { verb , input , idempotency_key } , act );

		if ( !waits && await Away.look() && !Away.isUpdating ) throw Waiting.offline();
		const isBatch = verb === "docs.batch";
		// What a side of a mirror does is the shell's alone to say.
		if ( ( input.mirror ?? null ) !== null ) throw Fields.wrong( "mirror" , "A page cannot say that." );
		const changes = isBatch ? this.readBatch( page , input ) : [ this.readChange( page , verb , input ) ];
		let mustWait = false;
		try { await Sharing.mayPlace( page , changes ); } catch ( error ) {
			// The person is asked again before a change is sent that waited, and only then.
			mustWait = canWait && changes.every( ( { collection } ) => Waiting.takes( page , collection ) ) && Waiting.isLost( error ) && await Away.check();
			if ( !mustWait ) throw error;
		}
		try {
			const results = await Waiting.save( page , { changes , act , idempotency_key , clash , canWait , mustWait , keepsAll: isBatch && input.keeps_all === true } , ( once ) => this.change( page , { verb , input , isBatch , idempotency_key } , changes , act , once ) );
			return { result: isBatch ? { results } : results[ 0 ] };
		} catch ( error ) {
			if ( error.envelope ) return { envelope: error.envelope };
			if ( !isBatch && error instanceof HostError ) delete error.details.index;
			throw error;
		}
	},

	// lookPlain asks the host for docs that it can read. It gives null if one is there that it
	// cannot.
	async lookPlain( page , collection , verb , input ) {
		const envelope = await Page.send( page , { verb , input } );
		const items = envelope.result?.items ?? [ envelope.result ];
		if ( items.some( ( item ) => item?.sealed ) ) {
			this.copy( page , collection ).hasSealed = true;
			return null;
		}
		for ( const item of items ) if ( item?.mode ) item.mode = "host-readable";
		if ( Waiting.LOOKS.has( verb ) && Waiting.keeps( page , collection ) ) {
			const seen = this.seen( page , collection );
			// One with only some of its fields is not the doc.
			if ( ( input.fields ?? null ) === null ) seen.keep( items.filter( Boolean ) ).catch( ( error ) => console.warn( error ) );
			if ( envelope.error?.code === "not_found" && typeof input.id === "string" ) seen.drop( input.id );
		}
		return { envelope };
	},

	// change makes changes with the host, and gives a result for each.
	async change( page , { verb , input , isBatch , idempotency_key } , changes , act , once ) {
		const plain = await Promise.all( changes.map( ( { collection } ) => this.isPlain( page , collection ) ) );
		if ( plain.every( Boolean ) ) {
			for ( const { collection } of changes ) await this.allow( page , collection );
			const envelope = await Page.send( page , { verb , input: { ...input , ...once && { once } } , idempotency_key , ...act } );
			if ( !envelope.error ) return isBatch ? envelope.result.results : [ envelope.result ];
			if ( envelope.error.code !== "end_to_end" ) throw Object.assign( new HostError( envelope.status , envelope.error ) , { envelope } );
			for ( const { collection } of changes ) this.copy( page , collection ).hasSealed = true;
		}
		return this.write( page , changes , act , { ...once && { once } , ...isBatch && input.keeps_all === true && { keeps_all: true } } );
	},

	// createShared makes a doc and then shares it. Whoever it is for is asked about first.
	async createShared( page , { input , ...request } ) {
		const { verb , idempotency_key , ...act } = request;
		const { share , ...rest } = input;
		const collection = this.collection( page , input , true );
		// The host does not choose which doc gets shared. A second try means the same one.
		rest.id ??= idempotency_key ? Crypt.shortHash( `${idempotency_key} 0` ) : Transport.newId();
		const context = await Sharing.open( page );
		const changes = Sharing.read( { share } , "share" ).filter( ( { account , can } ) => account !== context.me && can !== null );
		await Sharing.loadGroups( context , changes );
		await Sharing.allow( page , context , [] , changes );
		if ( !await this.isPlain( page , collection ) ) await Sharing.check( page , context , changes );
		const made = await this.run( page , { ...request , input: rest } , false );
		const result = made.result ?? made.envelope.result;
		if ( !result ) return made;
		const { sealed } = await Sharing.itemOf( page , collection , rest.id );
		// One that is sealed was made just now, or it is another one that the host hid until now.
		if ( result.id !== rest.id || sealed && sealed.action !== act.action_id ) throw this.copy( page , collection ).bad( rest.id );
		await Sharing.change( page , context , collection , rest.id , changes , act , true );
		return made;
	},

	failure( status , code , message , details ) {
		return new HostError( status , { code , message , source: "host" , details } );
	},

	// Lambdas.

	// call lets a lambda open the docs that the page names, and only those.
	async call( page , { verb , input , idempotency_key , ...act } ) {
		const action_id = act.action_id ??= Transport.newId();
		const name = this.text( input , "lambda" );
		const { docs , ...rest } = input;
		const full = name.split( "/" ).length === 2 ? `${page.repo}/${name}` : name;
		const lambda = page.lambdas.find( ( one ) => one.name === full );
		if ( !lambda ) throw this.failure( 403 , "not_listed" , `This page or lambda does not list ${name}.` , { name } );
		const parts = ( input.docs ?? null ) === null ? [] : Fields.list( input , "docs" ).map( ( part ) => this.readPart( page , lambda , part ) );
		if ( ( input.into ?? null ) !== null ) parts.push( this.readInto( page , input.into ) );
		// A job can be found again by the docs that it is for.
		rest.about ??= this.aboutOf( parts );
		const closed = [];
		// The host opens the others by itself.
		for ( const part of parts ) if ( !await this.isPlain( page , part.collection ) ) closed.push( part );
		if ( closed.length === 0 || await Picks.opens( page , closed ) ) return { envelope: await Page.send( page , { verb , input: rest , idempotency_key , ...act } ) };
		await Sites.allow( page , lambda );
		for ( let isLast = false; ; isLast = true ) {
			const given = await this.permit( page , lambda , closed , action_id );
			const envelope = await Page.send( page , { verb , input: { ...rest , docs: given } , idempotency_key , ...act } );
			// The account has a newer key. The lambda did not run.
			const isOld = envelope.error?.source === "host" && envelope.error.code === "changed" && envelope.error.details?.key_number;
			if ( typeof envelope.job === "string" ) Jobs.keyed.add( envelope.job );
			if ( !isOld || isLast ) return { envelope };
			await Promise.all( closed.map( ( { collection } ) => this.copy( page , collection ).open( true ) ) );
		}
	},

	// readPart reads one entry of a call's docs.
	aboutOf( parts ) {
		return parts.flatMap( ( { collection , ids } ) => [ ...ids ?? [] ].map( ( id ) => ( { collection: collection.name , id } ) ) ).slice( 0 , this.MOST_ABOUT );
	},

	readPart( page , lambda , part ) {
		const wrong = ( message ) => Fields.wrong( "docs" , message );
		if ( !Fields.isObject( part ) ) throw wrong( "docs must be a list of objects." );
		const [ change , create ] = [ part.change ?? false , part.create ?? false ];
		if ( typeof change !== "boolean" || typeof create !== "boolean" ) throw wrong( "change and create must be true or false." );
		const collection = this.collection( page , part , change || create );
		const { name } = collection;
		if ( !Object.hasOwn( lambda.collections , name ) ) throw this.failure( 403 , "not_listed" , `This lambda does not list ${name}.` , { name } );
		if ( ( change || create ) && lambda.collections[ name ] !== "write" ) throw this.failure( 403 , "not_allowed" , `This lambda can only read ${name}.` );
		if ( ( part.ids ?? null ) !== null && ( part.where ?? null ) !== null ) throw wrong( "Send either ids or where." );
		const ids = ( part.ids ?? null ) === null ? null : new Set( Fields.list( part , "ids" ).map( ( id ) => this.checkId( id , "docs" ) ) );
		return { collection , change , create , ids , takes: Query.read( { where: part.where } , [] ).condition ?? ( () => true ) };
	},

	// readInto reads the doc that a lambda is to bring files into. The lambda does not see the doc,
	// but the host needs its key to add the files.
	readInto( page , into ) {
		if ( !Fields.isObject( into ) ) throw Fields.wrong( "into" , "into must be an object with collection and doc." );
		return { collection: this.collection( page , into , true ) , change: true , create: false , ids: new Set( [ this.checkId( into.doc , "into" ) ] ) , takes: () => true };
	},

	// permit gives the keys of the docs, and signs what the lambda may change.
	async permit( page , lambda , parts , action ) {
		// The host chose the names in them, so they start without any.
		const [ keys , collections ] = [ Object.create( null ) , Object.create( null ) ];
		let count = 0;
		for ( const { collection , change , create , ids , takes } of parts ) {
			const { id } = collection;
			const copy = this.copy( page , collection );
			if ( ids && ids.size <= this.FEW ) await this.fetch( page , collection , [ ...ids ] );
			else await this.sync( page , collection );
			const all = ids ? [ ...ids ].map( ( one ) => copy.find( one ) ).filter( Boolean ) : [ ...copy.docs.values() ];
			const docs = all.filter( ( doc ) => doc.item.sealed && copy.isThere( doc ) && !copy.isBroken( doc ) && takes( copy.dataOf( doc ) ) );
			keys[ id ] ??= Object.create( null );
			for ( const { item } of docs ) {
				if ( Object.hasOwn( keys[ id ] , item.uuid ) ) continue;
				if ( ++count > this.MOST_OPENED ) throw this.failure( 413 , "too_big" , `A lambda can open ${this.MOST_OPENED} docs at most in one call.` , { limit: this.MOST_OPENED } );
				const key = copy.keyOf( item );
				keys[ id ][ item.uuid ] = Crypt.base64( key );
				Crypt.wipe( key );
			}
			if ( !change && !create ) continue;
			const rights = collections[ id ] ??= { change: Object.create( null ) , create: false };
			rights.create ||= create;
			// With the revision and the key it has now. The lambda's changes come after the one and
			// keep the other.
			if ( change ) for ( const { item } of docs ) rights.change[ item.uuid ] = [ item.revision , Crypt.shortHash( item.sealed.key ) ];
		}
		const copy = this.copy( page , parts[ 0 ].collection );
		await copy.open();
		const { newest , all } = copy.keys;
		// The action already ties it to one call, so a clock that is a little wrong does not
		// matter.
		const ends = new Date( Date.now() + this.PERMIT_FOR ).toISOString();
		const permit = JSON.stringify( { lambda: lambda.name , sign: lambda.sign , instance: page.instance.id , account: page.me.id , action , ends , collections } );
		const signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , "lambda.permit" , [ permit ] ) );
		return { permit , signature , key_number: newest , keys };
	},

	// Collections.

	text( input , name ) {
		const value = input[ name ] ?? null;
		if ( value === null ) throw Fields.wrong( name , `${name} is missing.` );
		if ( typeof value !== "string" ) throw Fields.wrong( name , `${name} must be a text.` );
		return value;
	},

	// collection finds the one that an input names. Nothing is said to the host about one
	// that the page does not list, because it would have to be said in the open.
	collection( page , input , writes = false ) {
		const name = this.text( input , "collection" );
		const found = page.collections.find( ( one ) => one.name === name );
		if ( !found ) throw this.failure( 403 , "not_listed" , `This page or lambda does not list ${name}.` , { name } );
		if ( writes && found.is_written ) throw this.failure( 403 , "only_lambdas" , `Only the lambdas that ${name} lists can change something there.` );
		if ( writes && found.access !== "write" ) throw this.failure( 403 , "not_allowed" , `This page or lambda can only read ${name}.` );
		return found;
	},

	seen( page , { id } ) {
		const place = `${id} ${page.me.id}`;
		if ( !this.seens.has( place ) ) this.seens.set( place , new Seen( place ) );
		return this.seens.get( place );
	},

	copy( page , { id , delete_after , offline } ) {
		const place = `${id} ${page.me.id}`;
		if ( page.link && !this.copies.has( place ) ) this.copies.set( place , new Visited( id , page ) );
		if ( !this.copies.has( place ) ) this.copies.set( place , new Copy( id , page.instance.id , page.me.id ) );
		const copy = this.copies.get( place );
		if ( delete_after !== undefined ) copy.deleteAfter = delete_after;
		if ( offline !== undefined ) copy.isOff = offline === "off";
		copy.ask = ( verb , input ) => this.ask( page , verb , input );
		copy.allow = async () => page.link || this.allow( page , page.collections.find( ( one ) => one.id === id ) );
		return copy;
	},

	// isPlain says whether the host can answer for a collection by itself. If this browser
	// has ever seen a sealed doc there, nothing the host says makes it so.
	async isPlain( page , collection ) {
		if ( collection.new_docs !== "host-readable" || collection.has_sealed ) return false;
		const copy = this.copy( page , collection );
		await copy.load();
		return !copy.hasSealed;
	},

	// isAllowed says whether the owner signed that the host can read a collection. If that
	// was not with the newest key, `isSure` is false for a mode that this browser never saw
	// while its key was the newest. A device that was removed can have made it.
	async isAllowed( page , { id , mode } ) {
		return ( await this.modeOf( page , { id , mode } ) ).isReadable;
	},

	async modeOf( page , { id , mode } ) {
		const no = { isReadable: false , isNewest: false , isSure: false };
		const copy = this.copy( page , { id } );
		await copy.open();
		// 0 says that this browser has not seen one.
		if ( !mode || !( mode.number >= 1 ) || mode.number < copy.modeNumber ) return no;
		try {
			const key = copy.keys.all.get( mode.key_number ) ?? ( copy.keys = await Keys.of( copy.account , true ) ).all.get( mode.key_number );
			const kind = { "host-readable": 1 , "end-to-end": 2 }[ mode.mode ];
			if ( !key || !await Crypt.check( key.sign , "collection.mode" , [ copy.instance , id , mode.number , kind ] , Crypt.fromBase64( mode.signature ) ) ) return no;
			if ( copy.proofOf( key , Crypt.fromBase64( mode.signature ) ) !== mode.proof ) return no;
		} catch ( error ) {
			if ( error instanceof HostError ) throw error;
			return no;
		}
		const isNewest = mode.key_number === copy.keys.newest;
		const isSame = mode.number === copy.modeNumber && mode.signature === copy.modeSign;
		// Another one with the number of one that this browser saw. A device that was removed can only have
		// made that one if the newest key signed this one.
		if ( mode.number === copy.modeNumber && copy.modeSign && !isSame && !( isNewest && copy.modeSure < mode.number ) ) return no;
		const isNews = !isSame || isNewest && mode.number > copy.modeSure;
		// Which one it saw was not kept once, and then nothing says that it was this one.
		if ( !isSame && copy.modeSure === mode.number ) copy.modeSure = 0;
		Object.assign( copy , { modeNumber: mode.number , modeSign: mode.signature } );
		if ( isNewest ) copy.modeSure = mode.number;
		if ( isNews ) copy.save();
		return { isReadable: mode.mode === "host-readable" , isNewest , isSure: copy.modeSure === mode.number };
	},

	// allow asks the owner once whether the host can read what is saved in a collection.
	// A No counts for as long as the page is open.
	async allow( page , collection ) {
		page.asked ??= new Map();
		const { id } = collection;
		// The answer that everyone waits for can be one that nobody has to give.
		if ( !page.asked.has( id ) ) page.asked.set( id , this.askFor( page , collection ).catch( ( error ) => { page.asked.delete( id ); throw error; } ) );
		if ( !await page.asked.get( id ) ) throw this.failure( 403 , "mode_not_allowed" , "The owner did not allow the host to read this collection." );
	},

	async askFor( page , collection ) {
		const found = await this.modeOf( page , collection );
		if ( found.isReadable && found.isNewest ) return true;
		const { name } = collection;
		// What the owner allowed before is only signed again with the newest key.
		const isYes = found.isReadable && found.isSure || await Ask.show( Text.get( "ask.mode_heading" ) , Text.get( "ask.mode" , { name , app: page.app.name } ) , Text.get( "ask.allow" ) , Text.get( "ask.not_now" ) );
		if ( !isYes || !Page.isOpen( page ) ) return false;
		await this.signMode( page , collection , true , ( mode ) => this.ask( page , "collections.sign_mode" , { collection: name , ...mode } ) , async () => {
			await this.lookAgain( page );
			return page.collections.find( ( { id } ) => id === collection.id );
		});
		return true;
	},

	// signMode signs whether the host can read what is saved in a collection. `send` gives
	// that to the host, and `lookAgain` gets the collection as it is now.
	async signMode( page , collection , isReadable , send , lookAgain ) {
		const copy = this.copy( page , collection );
		for ( const end = Date.now() + this.TRY_FOR; ; ) {
			const { newest , all } = copy.keys;
			const number = Math.max( copy.modeNumber , collection.mode?.number ?? 0 ) + 1;
			const signature = await Crypt.sign( all.get( newest ).signer , "collection.mode" , [ copy.instance , collection.id , number , isReadable ? 1 : 2 ] );
			const mode = { mode: isReadable ? "host-readable" : "end-to-end" , number , key_number: newest , signature: Crypt.base64( signature ) , proof: copy.proofOf( all.get( newest ) , signature ) };
			// The host can keep it and say that it did not. Then nothing else ever gets the same number.
			Object.assign( copy , { modeNumber: number , modeSign: mode.signature } );
			copy.save();
			await copy.saving;
			try {
				await send( mode );
				copy.modeSure = number;
				collection.mode = mode;
				copy.save();
				return;
			} catch ( error ) {
				if ( error.code !== "changed" || Date.now() > end ) throw error;
				if ( error.details.key_number ) await copy.open( true );
				// Another device has just signed one.
				else collection = await lookAgain() ?? collection;
				const found = await this.modeOf( page , collection );
				if ( found.isReadable === isReadable && found.isNewest ) return;
			}
		}
	},

	// lookAgain asks what the collections of the page are now.
	async lookAgain( page ) {
		const problem = await Page.renew( page , page.key );
		if ( problem ) throw new HostError( problem.status , problem.error );
	},

	async takesPlain( page , collection ) {
		// What somebody with a link reads was decided by others.
		if ( page.link ) return collection.new_docs === "host-readable";
		return collection.new_docs === "host-readable" || this.isAllowed( page , collection );
	},

	// showClosed says once for each page how to open docs here.
	async showClosed( page ) {
		// A page that is held until the person goes on has a line about it already.
		if ( page.saidClosed || !Page.isShown( page ) || Pass.held ) return;
		page.saidClosed = true;
		const isYes = await Ask.show( Text.get( "account.closed_heading" ) , Text.get( "home.closed" ) , Text.get( "home.closed_link" ) , Text.get( "ask.not_now" ) );
		if ( !isYes || !Page.isShown( page ) ) return;
		history.pushState( null , "" , "/_host/account" );
		Shell.open();
	},

	// ask uses a verb with the key of the page.
	async ask( page , verb , input , act ) {
		const idempotency_key = Transport.newId();
		const envelope = await Updating.insist( page , () => Page.send( page , { verb , input , idempotency_key , ...act } ) , Boolean( input.once ?? input.batches ) );
		if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
		return envelope.result;
	},

	// Reading.

	checkId( id , field ) {
		if ( typeof id !== "string" || !/^[\w.~-]{1,128}$/.test( id ) || id === "." || id === ".." ) {
			throw Fields.wrong( field , "An ID has 1 to 128 letters, digits, dots, dashes, _ and ~." );
		}
		return id;
	},

	// get, list and query take the docs as they were in `past`, if that is what is asked for.
	async get( page , collection , input , past = null ) {
		const chosen = Fields.chosen( input );
		const [ id , ids ] = [ input.id ?? null , input.ids ?? null ];
		if ( ( id === null ) === ( ids === null ) ) throw Fields.wrong( "id" , "Send either id or ids." );
		const copy = past ?? this.copy( page , collection );
		if ( ids === null ) {
			this.checkId( this.text( input , "id" ) , "id" );
			if ( !past ) await this.fetch( page , collection , [ id ] );
			const doc = copy.find( id );
			if ( !doc ) throw this.noDoc();
			return this.show( page , copy , doc , chosen );
		}
		const wanted = new Set( Fields.list( input , "ids" ).map( ( id ) => this.checkId( id , "ids" ) ) );
		if ( ids.length > this.MOST ) throw Fields.wrong( "ids" , `ids can have ${this.MOST} at most.` );
		if ( !past ) await this.fetch( page , collection , [ ...wanted ] );
		const items = [ ...wanted ].map( ( id ) => copy.find( id ) ).filter( Boolean );
		return { items: items.map( ( doc ) => this.show( page , copy , doc , chosen ) ) , missing: [ ...wanted ].filter( ( id ) => !copy.find( id ) ) };
	},

	noDoc() {
		return this.failure( 404 , "not_found" , "There is no such doc." );
	},

	// fetch gets the newest state of these docs.
	async fetch( page , collection , ids ) {
		const copy = this.copy( page , collection );
		await copy.open();
		const takesPlain = await this.takesPlain( page , collection );
		if ( ids.length === 0 ) return;
		const asked = ++Copy.clock;
		const answer = await this.ask( page , "docs.get" , { collection: collection.name , ids } );
		const left = new Set( ids );
		for ( const { id , uuid , is_mirrored } of answer.items ) {
			if ( !left.delete( id ) ) throw copy.bad( id );
			if ( is_mirrored ) copy.mirrored.add( uuid ); else copy.mirrored.delete( uuid );
		}
		// The one that this browser knows with that ID was deleted, which has to be signed.
		if ( answer.items.some( ( item ) => copy.isReplaced( item ) ) ) await this.sync( page , collection );
		await copy.take( answer , asked , takesPlain );
		copy.saveNew();
		// One that this browser knows was deleted, or the host hides it.
		if ( ![ ...left ].some( ( id ) => copy.isHidden( id , asked ) ) ) return;
		await this.sync( page , collection );
		const hidden = [ ...left ].find( ( id ) => copy.isHidden( id , asked ) );
		if ( hidden ) throw copy.bad( hidden );
	},

	async sync( page , collection ) {
		const takesPlain = await this.takesPlain( page , collection );
		await this.copy( page , collection ).sync( ( verb , input ) => this.ask( page , verb , { ...input , collection: collection.name } ) , takesPlain );
	},

	// `copy` can also be how the docs were once, or what this browser knows of them. Only a Copy, and
	// what was made from one, knows which are mirrored.
	show( page , copy , doc , chosen ) {
		const { list } = doc.item;
		return this.showAs( { ...doc.item , ...Picks.hides( page ) && { mode: undefined } , ...list && doc.item.sealed && { can: copy.lists.rights( list.id )?.can ?? "read" } , ...copy.mirrored?.has( doc.item.uuid ) && { is_mirrored: true } } , copy.dataOf( doc ) , chosen );
	},

	showAs( { id , uuid , revision , mode , owner , by , list , can , through , can_send , created_at , changed_at , delete_at , is_mirrored } , opened , chosen ) {
		// The page gets plain JavaScript numbers, as from any answer of the host.
		const data = JSON.parse( JSON.stringify( Fields.pick( opened , chosen ) ) );
		return { id , uuid , revision , mode , ...owner && { owner } , ...list && { ...by && { by } , list } , ...can && { can } , ...through && { through , can_send } , created_at , changed_at , ...delete_at && { delete_at } , ...is_mirrored && { is_mirrored } , data };
	},

	async allOf( page , collection , past ) {
		if ( past ) return [ ...past.docs.values() ];
		await this.sync( page , collection );
		const copy = this.copy( page , collection );
		return [ ...copy.docs.values() ].filter( ( doc ) => copy.isThere( doc ) && !copy.isBroken( doc ) );
	},

	async list( page , collection , input , past = null ) {
		const chosen = Fields.chosen( input );
		const [ limit , cursor ] = [ input.limit ?? this.USUAL , input.cursor ?? "" ];
		if ( !Number.isInteger( limit ) || limit < 1 || limit > this.MOST ) throw Fields.wrong( "limit" , `limit can be 1 to ${this.MOST}.` );
		if ( typeof cursor !== "string" || cursor !== "" && !/^[\da-f]{8}(-[\da-f]{4}){3}-[\da-f]{12}$/.test( cursor ) ) throw Fields.wrong( "cursor" , "That cursor is not good." );
		const docs = ( await this.allOf( page , collection , past ) ).filter( ( { item } ) => item.uuid > cursor );
		docs.sort( ( one , other ) => Fields.compareTexts( one.item.uuid , other.item.uuid ) );
		const shown = docs.slice( 0 , limit );
		const copy = past ?? this.copy( page , collection );
		return { items: shown.map( ( doc ) => this.show( page , copy , doc , chosen ) ) , next: docs.length > limit ? shown.at( -1 ).item.uuid : "" };
	},

	async query( page , collection , input , past = null ) {
		const chosen = Fields.chosen( input );
		const query = Query.read( input , collection.text.map( ( path ) => Fields.path( path , "search" ) ) );
		const copy = past ?? this.copy( page , collection );
		const all = await this.allOf( page , collection , past );
		const indexed = new Set( [ ...collection.filter , ...collection.text ].map( ( path ) => Fields.show( Fields.path( path , "where" ) ) ) );
		const unknown = query.fields.map( ( path ) => Fields.show( path ) ).find( ( path ) => !indexed.has( path ) );
		if ( unknown && all.length > this.MOST_OPENED ) {
			throw this.failure( 400 , "needs_index" , `The collection is too large to look through without an index of ${unknown}.` , { field: unknown } );
		}
		const { places , more , extras } = Query.run( query , all.map( ( doc ) => ( { uuid: doc.item.uuid , data: copy.dataOf( doc ) , doc } ) ) );
		return {
			items: places.map( ( place ) => this.show( page , copy , place.doc.doc , chosen ) ),
			next: more ? Query.cursor( query , places.at( -1 ) ) : "",
			...JSON.parse( JSON.stringify( extras ) ),
		};
	},

	// Earlier states and the trash.

	// old asks for earlier states, and then for what changed, so that this tab knows of
	// everything that came after them.
	async old( page , collection , verb , input ) {
		const copy = this.copy( page , collection );
		await copy.open();
		const { fields , ...rest } = input;
		const answer = await this.ask( page , verb , rest );
		await this.sync( page , collection );
		return { copy , answer };
	},

	// openOld gives them as the page sees them. `more` is what else the host says of each.
	async openOld( copy , { items , next , ...given } , chosen , more ) {
		const proofs = copy.proofsOf( given );
		const shown = await Promise.all( items.map( async ( item ) => ( { ...this.showAs( { ...item , mode: item.sealed ? "end-to-end" : "host-readable" } , await copy.openOld( item , proofs ) , chosen ) , ...more( item ) , ...item.sealed && await copy.isDoubtful( item , proofs ) && { is_doubtful: true } } ) ) );
		return { items: shown , next };
	},

	async trash( page , collection , input ) {
		const chosen = Fields.chosen( input );
		const { copy , answer } = await this.old( page , collection , "docs.trash" , input );
		// Someone can have brought one back meanwhile.
		const items = answer.items.filter( ( { uuid , revision } ) => {
			const known = copy.docs.get( uuid )?.item;
			return !known || known.expired || known.deleted || known.revision <= revision;
		});
		return this.openOld( copy , { ...answer , items } , chosen , ( { deleted } ) => ( { deleted } ) );
	},

	async copiesOf( page , collection , input ) {
		const chosen = Fields.chosen( input );
		const { copy , answer } = await this.old( page , collection , "docs.copies" , input );
		const id = this.checkId( this.text( input , "id" ) , "id" );
		const isRight = ( item , at ) => item.id === id && item.uuid === copy.ids.get( id ) && ( at === 0 || item.revision < answer.items[ at - 1 ].revision ) && ( input.revision ?? item.revision ) === item.revision;
		if ( !answer.items.every( isRight ) ) throw copy.bad( id );
		return this.openOld( copy , answer , chosen , ( { by , kept_at } ) => ( { by , kept_at } ) );
	},

	// bringBack makes an earlier state of a doc the newest one: the last one of a doc in the
	// trash, or any old copy.
	async bringBack( page , { verb , input , idempotency_key } , act ) {
		const collection = this.collection( page , input , true );
		const id = this.checkId( this.text( input , "id" ) , "id" );
		if ( await this.isPlain( page , collection ) ) {
			// The host has that state already, so nobody has to allow it.
			const envelope = await Page.send( page , { verb , input , idempotency_key , ...act } );
			if ( envelope.error?.code !== "end_to_end" ) return { envelope };
			this.copy( page , collection ).hasSealed = true;
		}
		const send = () => Page.send( page , { verb , input , idempotency_key , ...act } );
		const work = { "docs.restore": () => this.restore( page , collection , id , act ) , "docs.go_back": () => this.goBack( page , collection , id , input.revision , act ) }[ verb ];
		const result = await this.inTurn( [ { collection , id } ] , work );
		// The host does it with a doc that it can read, and says why with any other.
		return result ? { result } : { envelope: await send() };
	},

	async goBack( page , collection , id , revision , act ) {
		if ( !Number.isSafeInteger( revision ) || revision < 1 ) throw Fields.wrong( "revision" , "revision must be 1 or more." );
		const { copy , answer } = await this.old( page , collection , "docs.copies" , { collection: collection.name , id , revision } );
		const [ item ] = answer.items;
		if ( !item?.sealed ) return null;
		if ( item.id !== id || item.revision !== revision || item.uuid !== copy.ids.get( id ) ) throw copy.bad( id );
		const proofs = copy.proofsOf( answer );
		const data = await copy.openOld( item , proofs );
		if ( await copy.isDoubtful( item , proofs ) ) await this.askDoubtful( page , collection , data );
		const change = { verb: "docs.replace" , input: { data } , collection , isNew: false , id , base: null , create: false };
		const [ { created , ...done } ] = await this.write( page , [ change ] , act );
		return done;
	},

	// askDoubtful asks before this account signs a state that somebody can have made only now.
	async askDoubtful( page , { name_field } , data ) {
		const name = Fields.nameOf( data , name_field ) || Text.get( "undo.something" );
		const isYes = await Ask.show( Text.get( "ask.from_app" , { app: page.app.name } ) , Text.get( "ask.doubtful" , { name } ) , Text.get( "ask.allow" ) , Text.get( "ask.not_now" ) );
		if ( !isYes ) throw this.failure( 403 , "not_allowed" , "The person did not want that." );
	},

	async restore( page , collection , id , act ) {
		let isAsked = false;
		for ( const end = Date.now() + this.TRY_FOR; ; ) {
			const { copy , answer } = await this.old( page , collection , "docs.trash" , { collection: collection.name , id } );
			const [ item ] = answer.items;
			if ( !item?.sealed ) return null;
			if ( item.id !== id ) throw copy.bad( id );
			const proofs = copy.proofsOf( answer );
			const data = await copy.openLast( item.uuid , item , proofs );
			const before = copy.docs.get( item.uuid ).item;
			// This browser may have seen what it was.
			if ( !isAsked && !before.was && await copy.isDoubtful( item , proofs ) ) {
				await this.askDoubtful( page , collection , data );
				isAsked = true;
			}
			const { item: next , note } = await copy.seal( before , id , data , false , act , this.about( collection , [ { kind: "restored" } ] , data ) );
			try {
				const { results: [ done ] } = await this.ask( page , "docs.batch" , { changes: [ this.entryOf( collection , next , { ...note , restore: true } ) ] } , act );
				copy.learn( next , done );
				return { id , uuid: next.uuid , revision: next.revision };
			} catch ( error ) {
				if ( error.code !== "changed" || Date.now() > end ) throw error;
				if ( error.details.key_number ) await copy.open( true );
			}
		}
	},

	// about says what a note has to have in it. Nothing is taken back in a collection for
	// throwaway docs.
	about( { is_throwaway , name_field } , changes , data ) {
		return is_throwaway ? null : { name: Fields.nameOf( data , name_field ) , changes };
	},

	// entryOf is how a sealed doc goes to the host.
	entryOf( collection , { id , uuid , revision , deleted , sealed , list } , more ) {
		const { action , ...rest } = sealed;
		if ( list ) Object.assign( rest , { list: list.id , list_number: list.number , secret_number: list.secret } );
		return { verb: "docs.put" , input: { collection: collection.name , id , uuid , revision , deleted , ...rest , ...more } };
	},

	// Changing.

	readBatch( page , input ) {
		return Fields.list( input , "changes" ).map( ( change , index ) => {
			try {
				const wrong = ( message ) => Fields.wrong( "changes" , message );
				if ( !Fields.isObject( change ) ) throw wrong( "A change must be an object." );
				if ( typeof change.verb === "string" && !this.CHANGES.has( change.verb ) ) throw wrong( "A batch cannot have that verb in it." );
				if ( typeof change.verb !== "string" || !Fields.isObject( change.input ) ) throw wrong( "A change needs a verb and an input." );
				return this.readChange( page , change.verb , change.input );
			} catch ( error ) {
				if ( error instanceof HostError ) error.details.index = index;
				throw error;
			}
		});
	},

	readChange( page , verb , input ) {
		if ( ( input.share ?? null ) !== null ) throw Fields.wrong( "share" , "Only docs.create by itself takes share." );
		// The person is asked about people and groups. A page does not go by lists.
		if ( ( input.list ?? null ) !== null ) throw Fields.wrong( "list" , "Use share or group to say who a doc is for." );
		const collection = this.collection( page , input , true );
		const isNew = verb === "docs.create";
		const id = isNew && ( input.id ?? null ) === null ? null : this.checkId( this.text( input , "id" ) , "id" );
		const base = isNew ? null : input.base_revision ?? null;
		if ( base !== null && !( Number.isSafeInteger( base ) && base >= 0 ) ) throw Fields.wrong( "base_revision" , "base_revision must be a whole number." );
		const create = [ "docs.set" , "docs.replace" ].includes( verb ) ? input.create ?? false : isNew;
		if ( typeof create !== "boolean" ) throw Fields.wrong( "create" , "create must be true or false." );
		const isTimed = [ "docs.create" , "docs.set" ].includes( verb ) && input.delete_at !== undefined;
		return { verb , input , collection , isNew , id , base , create , ...isTimed && { delete_at: this.time( input.delete_at ) } };
	},

	// time reads when a doc deletes itself, in whole seconds as the host has it.
	time( text ) {
		if ( text === null ) return null;
		const at = typeof text === "string" && /^\d{4}-\d\d-\d\d[Tt ]\d\d:\d\d(:\d\d(\.\d+)?)?([Zz]|[+-]\d\d:?\d\d)$/.test( text ) ? Date.parse( text ) : NaN;
		if ( !( at > Date.now() ) ) throw Fields.wrong( "delete_at" , "delete_at must be a time to come, in RFC 3339." );
		return new Date( at ).toISOString().replace( /\.\d+Z$/ , "Z" );
	},

	// inTurn runs changes after all earlier ones of the same docs, so that a tab never gets
	// in its own way.
	async inTurn( changes , work ) {
		const places = changes.filter( ( { id } ) => id !== null ).map( ( { collection , id } ) => `${collection.id}/${id}` );
		const before = places.map( ( place ) => this.busy.get( place ) );
		const done = Promise.all( before ).then( work );
		const settled = done.catch( () => {} );
		for ( const place of places ) this.busy.set( place , settled );
		try {
			return await done;
		} finally {
			for ( const place of places ) if ( this.busy.get( place ) === settled ) this.busy.delete( place );
		}
	},

	// write makes changes on what this tab knows. If that turns out to be old, it gets the
	// newest and makes them again.
	async write( page , changes , act , more = {} ) {
		const isKnown = ( { collection , id } ) => this.copy( page , collection ).find( id ) !== null;
		await Promise.all( changes.map( ( { collection } ) => this.copy( page , collection ).open() ) );
		let stale = changes.filter( ( change ) => !change.isNew && !isKnown( change ) );
		let isFresh = stale.length === changes.length;
		for ( const end = Date.now() + this.TRY_FOR; ; ) {
			// One try can take as long as an update of the host.
			const isLast = Date.now() > end;
			await this.refresh( page , stale );
			let made;
			try {
				made = await this.make( page , changes , act );
			} catch ( error ) {
				if ( isFresh || !( error instanceof HostError ) || error.isAnswer ) throw error;
				[ stale , isFresh ] = [ changes.filter( ( { isNew } ) => !isNew ) , true ];
				continue;
			}
			for ( const { isPlain , collection } of made ) if ( isPlain ) await this.allow( page , collection );
			try {
				const { results } = await this.ask( page , "docs.batch" , { changes: made.map( ( { entry } ) => entry ) , ...more } , act );
				const answers = made.map( ( { item , collection , more } , at ) => {
					if ( !item ) return results[ at ];
					const { id , uuid , revision } = item;
					this.copy( page , collection ).learn( item , results[ at ] );
					return { id , uuid , revision , ...more };
				});
				return answers;
			} catch ( error ) {
				if ( !( error instanceof HostError ) || isLast ) throw error;
				const failed = made[ error.details.index ];
				// Somebody can have changed who has the doc.
				if ( failed?.item?.list ) await this.copy( page , failed.collection ).lists.load( this.copy( page , failed.collection ).ask , [ { id: failed.item.list.id } ] , true );
				if ( error.code === "changed" && error.details.key_number ) {
					stale = [];
					await Promise.all( changes.map( ( { collection } ) => this.copy( page , collection ).open( true ) ) );
				} else if ( failed?.item && [ "changed" , "id_taken" , "not_found" ].includes( error.code ) && !changes[ error.details.index ].isNew ) {
					// It is in the trash, or someone made it just now. docs.get does not say which.
					if ( error.code === "id_taken" ) {
						await this.sync( page , failed.collection );
						if ( !this.copy( page , failed.collection ).find( failed.item.id ) ) throw this.noDoc();
					}
					stale = changes.filter( ( { isNew } ) => !isNew );
					await new Promise( ( resolve ) => { setTimeout( resolve , Math.random() * this.WAIT ); } );
				} else if ( failed?.isPlain && error.code === "end_to_end" ) {
					// The collection has other settings now, or someone made the doc anew.
					await this.lookAgain( page );
					for ( const change of changes ) change.collection = page.collections.find( ( { id } ) => id === change.collection.id ) ?? change.collection;
					stale = changes.filter( ( { isNew } ) => !isNew );
				} else {
					throw error;
				}
			}
		}
	},

	async refresh( page , changes ) {
		const byCollection = Map.groupBy( changes , ( { collection } ) => collection );
		await Promise.all( [ ...byCollection ].map( ( [ collection , changes ] ) => {
			const ids = [ ...new Set( changes.map( ( { id } ) => id ) ) ];
			return ids.length > this.FEW ? this.sync( page , collection ) : this.fetch( page , collection , ids );
		}));
	},

	// make gives the entry of docs.batch for each change. Later ones of the same doc build
	// on earlier ones.
	async make( page , changes , act ) {
		// The state of each doc after the changes so far, by its place.
		const now = new Map();
		const made = [];
		for ( const [ index , change ] of changes.entries() ) {
			try { made.push( await this.makeOne( page , change , act , now ) ); } catch ( error ) {
				if ( error instanceof HostError ) error.details.index = index;
				throw error;
			}
		}
		return made;
	},

	async makeOne( page , { verb , input , collection , isNew , id , base , create , delete_at , to } , act , now ) {
		const copy = this.copy( page , collection );
		const place = `${collection.id}/${id}`;
		const known = id === null ? null : copy.find( id );
		const before = now.get( place ) ?? ( known && { item: known.item , read: () => copy.dataOf( known ) } );
		const isThere = Boolean( before ) && !before.item.deleted;
		const plain = { isPlain: true , collection , entry: { verb , input } };

		// Whether the ID of a deleted doc is free again, the host has to say.
		if ( isNew && isThere ) throw this.failure( 409 , "id_taken" , "There is already a doc with this ID." );
		// The host knows the newest state of a doc that it can read.
		if ( isThere && !before.item.sealed ) return plain;
		if ( !isNew ) {
			const revision = isThere ? before.item.revision : null;
			if ( base !== null && base !== revision ) throw this.failure( 412 , "changed" , "The doc changed since it was read." , revision === null ? {} : { revision } );
			if ( !isThere && !create ) throw this.noDoc();
		}
		if ( !isThere && collection.new_docs === "host-readable" ) {
			if ( id !== null ) now.set( place , { item: { id , deleted: false } } );
			return plain;
		}

		const old = isThere ? before.read() : {};
		const { data , more } = to ? { data: old , more: {} } : Fields.change( verb , input , old );
		const list = to ?? ( isThere ? undefined : await Sharing.placeFor( page , collection , input ) );
		const ends = delete_at === undefined ? isThere ? before.item.delete_at : undefined : delete_at;
		const isDeleted = verb === "docs.delete";
		if ( isThere && before.item.list && ends !== before.item.delete_at ) await copy.checkAdder( before.item.list.id , () => ( ends ? Date.parse( ends ) : null ) !== ( before.item.delete_at ? Date.parse( before.item.delete_at ) : null ) );
		const about = this.about( collection , to ? [] : isThere ? Back.changesOf( verb , input , old , data ) : [ { kind: "made" } ] , isDeleted ? old : data );
		const { item: next , note } = await copy.seal( isThere ? before.item : null , id , data , isDeleted , act , about , list );
		const item = { ...next , ...ends && { delete_at: ends } };
		now.set( `${collection.id}/${item.id}` , { item , read: () => data } );
		if ( verb === "docs.set" || verb === "docs.replace" ) more.created = !isThere;
		return { collection , item , more , entry: this.entryOf( collection , item , { ...note , ...delete_at !== undefined && { delete_at } } ) };
	},

	// forget leaves nothing of the docs in this browser.
	async forget() {
		this.close();
		await Store.forget();
	},

	// leave is for a session that ended. It leaves what this browser knows of the host.
	async leave() {
		this.close();
		await Store.leave();
	},

	close() {
		this.copies.clear();
		this.seens.clear();
		Keys.forget();
	},
};
