// The changes that wait for the host, and sending them. Every change of a page goes through here:
// it is written down in this browser before anybody knows whether it arrives, and goes away once
// the host has it. So a connection that breaks loses nothing.
//
// Each change has an ID of its own, `once`, by which the host makes it once at most. What is
// written down is sealed with a key of the account, so it can wait for the same person to sign in
// again.
const Waiting = {
	NAME: "lambda-waiting",
	// What a page can look at without the host.
	LOOKS: new Set( [ "docs.get" , "docs.list" , "docs.query" ] ),
	// How many go in one request, and how many changes these can have.
	AT_ONCE: 50,
	MOST_CHANGES: 400,
	// The same in bytes, so that a slow line gets something done.
	MOST_SIZE: 4_000_000,
	// After a break each browser waits up to this long, so that not all come at once, in
	// milliseconds.
	SPREAD: 5000,
	// How often one is sent again at once whose answer got lost, though the host is there.
	AGAIN: 2,
	// How long after it was sent first the host still knows a call that was left for later.
	KNOWN_FOR: 23 * 60 * 60 * 1000,
	// How long something that is asked for waits until what changed before it is sent.
	PATIENCE: 2000,
	// The longest rest between two tries, while the host is there and its answers get lost.
	LONGEST: 60_000,
	// How often one is tried again that others were faster with.
	TRIES: 20,
	// The same for one that takes too long.
	MOST_LATE: 8,
	// How often the host was too busy, one time after the other.
	passed: 0,
	WAIT: 50,
	// How often something looks whether a doc is saved.
	LOOK: 250,
	// How many changes that were saved are remembered, to take them back without the host.
	MOST_SAVED: 100,
	// Errors that say that the state of a doc was another one.
	STALE: new Set( [ "changed" , "id_taken" , "not_found" , "end_to_end" , "too_busy" ] ),

	// What waits, by its `once`, as far as this browser can open it.
	entries: new Map(),
	// This tab, and whether it sends.
	tab: "",
	sending: null,
	isAgain: false,
	timer: 0,
	// Until when nothing is sent, because it would not work.
	restUntil: 0,
	// Errors after which what waits goes on waiting, for example for the person to be back.
	HOLDS: new Set( [ "not_signed_in" , "owner_wrong" , "docs_closed" , "no_second" , "key_expired" , "other_account" ] ),
	// Which of them a page of an account got last, by its place.
	held: new Map(),
	// Whether somebody is signed in here, who can see what waits on any screen of the shell.
	isHere: false,
	// Whether something changed that other tabs have to hear of.
	hasNews: false,
	// The last number for the order.
	last: 0,
	channel: null,
	// Pages that no frame shows, by their address and account, to send with.
	pages: new Map(),

	start() {
		this.tab = Transport.newId();
		// The lock says that this tab is still there.
		navigator.locks.request( `${this.NAME} ${this.tab}` , () => new Promise( () => {} ) ).catch( () => {} );
		this.channel = new BroadcastChannel( this.NAME );
		this.channel.onmessage = ( { data: { app , touched } } ) => {
			this.look().then( () => {
				if ( touched && app === Page.current?.app?.id ) this.tellPage( Page.current , touched );
			} , ( error ) => console.error( error ) );
		};
		Away.listeners.add( ( isAway ) => {
			this.show();
			if ( !isAway ) this.sendSoon( Math.random() * this.SPREAD );
		});
		WaitingPanel.start();
	},

	// begin is for a page that was opened.
	begin() {
		this.restUntil = 0;
		this.show();
		this.look().catch( ( error ) => console.error( error ) );
	},

	// arrive is for a screen that shows who is signed in, and leave for one that does not yet.
	arrive( isPage ) {
		this.isHere = true;
		if ( !isPage ) this.look().catch( ( error ) => console.error( error ) );
	},

	leave() {
		this.isHere = false;
		this.show();
	},

	// look reads what other tabs wrote, and sends what nobody does.
	async look() {
		if ( !this.isHere || Page.current?.link ) return;
		await this.load();
		this.show();
		if ( !this.isHeld && this.due().length > 0 ) this.sendSoon();
	},

	// isHeld says whether nothing can be sent now: the host is away, or takes no changes.
	get isHeld() {
		return Away.isAway || Maintenance.isOn;
	},

	offline() {
		return Away.error();
	},

	isLost( error ) {
		return error instanceof HostError && Away.isLost( error );
	},

	// takes says whether the changes of a collection can wait here.
	takes( page , collection ) {
		return !page.link && !page.isApart && !Device.isShared && collection.offline === "edit" && collection.access === "write";
	},

	// keeps says whether the docs of a collection can be looked at without the host.
	keeps( page , collection ) {
		return !page.link && !page.isApart && !Device.isShared && [ "edit" , "read" ].includes( collection.offline );
	},

	// refuse gives an envelope for what needs the host, while it is away. While it is updated, the
	// library tries again by itself.
	refuse( verb ) {
		const isHere = verb.startsWith( "docs." ) || verb.startsWith( "page." ) || Uses.has( verb ) || [ "files.put" , "files.get" , "files.list" , "lambdas.follow" , "lambdas.start" ].includes( verb );
		if ( !Away.isAway || Away.isUpdating || isHere ) return null;
		const { status , code , message , source } = this.offline();
		return Transport.failed( status , code , message , { source } );
	},

	// Saving.

	// save makes changes that a page asked for, and gives a result for each. `send` does it with
	// the host. If that cannot be reached, they wait.
	async save( page , { changes , act , idempotency_key , clash , keepsAll , canWait = true , mustWait = false } , send ) {
		if ( !canWait || !changes.every( ( { collection } ) => this.takes( page , collection ) ) ) return Docs.inTurn( changes , () => send( null ) );
		// A page that asks for the same again means the same change.
		const once = /^[\da-f]{8}(-[\da-f]{4}){3}-[\da-f]{12}$/.test( idempotency_key ?? "" ) ? idempotency_key : Transport.newId();
		// A new doc has its ID from the start, so that it is known also if the answer gets lost.
		for ( const [ at , change ] of changes.entries() ) {
			if ( change.isNew && change.id === null ) change.input.id = change.id = Crypt.shortHash( `${once} ${at}` );
		}
		const entry = Object.assign( this.entryOf( page , "docs" , act , once ) , keepsAll && { keepsAll } , clash && { clash } );
		entry.changes = changes.map( ( { verb , input , collection , id } ) => ( { verb , input , collection: collection.name , of: collection.id , id } ) );
		return Docs.inTurn( changes , async () => {
			const same = this.entries.get( once );
			if ( same ) return same.changes.map( ( { id } ) => ( { id , ...same.state !== "asks" && { waiting: true } } ) );
			await this.remember( page , entry );
			if ( mustWait || this.isHeld || this.isBehind( entry ) ) return this.hand( page , entry );
			const written = this.write( entry );
			for ( let left = this.AGAIN; ; left-- ) {
				try {
					const results = await Away.race( () => send( { id: once } ) );
					this.isSaved( page , entry , results , written );
					return results;
				} catch ( found ) {
					let error = found;
					// Nothing was done, and it goes once the maintenance is over.
					if ( Maintenance.heard( error ) ) {
						await written;
						return this.hand( page , entry );
					}
					try {
						if ( await this.hasIt( page , entry , error ) ) {
							await this.checkSaved( page , entry );
							const results = await this.resultsOf( page , entry );
							this.isSaved( page , entry , results , written );
							return results;
						}
					} catch ( lost ) { error = lost; }
					// The first try can still be on its way, so one that would work later is not over.
					if ( !this.isLost( error ) && !( entry.wasSent && this.isPassing( error ) ) ) {
						written.then( () => this.remove( entry ) );
						throw error;
					}
					this.sent( entry );
					if ( !await Away.check() && left > 0 ) continue;
					await written;
					return this.hand( page , entry );
				}
			}
		});
	},

	// hasIt says whether the host saved a change whose answer got lost, after the next try gave an
	// error. That one can be about what the first try did, such as an ID that is taken now. If the
	// host does not say, it throws what counts as a lost answer.
	async hasIt( page , entry , error ) {
		if ( error.code === "already_saved" ) return true;
		if ( !entry.wasSent || !( error instanceof HostError ) || this.isLost( error ) ) return false;
		try {
			const answer = ( await this.ask( page , [ { entry , changes: [] } ] ) ).get( entry );
			if ( !answer.error ) return false;
			if ( answer.error.code === "already_saved" ) return true;
		} catch ( error ) {
			console.warn( error );
		}
		throw this.offline();
	},

	// resultsOf gives what the answer to a change said that got lost. Others can have changed the
	// docs since, so values come from what each was before.
	async resultsOf( page , entry ) {
		await this.newest( page , [ entry ] );
		const results = [];
		for ( const { verb , input , of , id , before } of entry.changes ) {
			const view = await this.viewOf( page , page.collections.find( ( one ) => one.id === of ) );
			const doc = view.find( id );
			const { more } = Fields.change( verb , input , before ?? ( doc && before === undefined ? view.dataOf( doc ) : {} ) );
			if ( verb === "docs.set" || verb === "docs.replace" ) more.created = before === null;
			results.push( { id , ...doc && { uuid: doc.item.uuid , revision: doc.item.revision } , ...more } );
		}
		return results;
	},

	// isShown does that for one that waited. It is kept, and the person sees that it was not saved.
	async isShown( page , entry ) {
		try {
			await this.checkSaved( page , entry );
			return true;
		} catch ( error ) {
			if ( !( error instanceof HostError ) || error.code !== "bad_doc" ) throw error;
			await this.stop( entry , "refused" , error );
			return false;
		}
	},

	// checkSaved refuses an answer that a change was saved before if nothing shows it. What a browser
	// sends itself it would miss later, but here it learned of nothing.
	async checkSaved( page , entry ) {
		await this.newest( page , [ entry ] );
		for ( const changes of Map.groupBy( entry.changes , ( { of , id } ) => `${of}/${id}` ).values() ) {
			const collection = page.collections.find( ( one ) => one.id === changes[ 0 ].of );
			if ( await Docs.isPlain( page , collection ) ) continue;
			if ( !await this.shows( page , collection , entry , changes , await Docs.takesPlain( page , collection ) ) ) throw Docs.copy( page , collection ).bad( changes[ 0 ].id );
		}
	},

	// shows says whether a doc shows all changes that an entry has for it. Each has a revision of its own,
	// which is signed with their action, in the doc itself or, if something else changed that since, in the
	// note of it. Another revision alone says nothing, and neither does a note by an API key, which made no
	// change of a browser, or one that a device can have made that was removed.
	// Nobody signs a doc that the host can read, so with `takesPlain` its word counts for those.
	async shows( page , collection , { act , sentOn } , changes , takesPlain ) {
		const copy = Docs.copy( page , collection );
		const [ { of , id } ] = changes;
		const doc = copy.docs.get( copy.ids.get( id ) );
		if ( !doc || doc.item.lost ) return false;
		const isThere = () => changes.every( ( change ) => this.isThere( copy , doc , change ) );
		if ( !doc.item.sealed ) return takesPlain || isThere();
		const { item } = doc;
		const isLast = item.sealed.action === act.action_id && !item.sealed.right && copy.signedBy( item ) === page.me.id;
		if ( isLast && changes.length === 1 || changes.at( -1 ).verb === "docs.delete" && item.deleted || isThere() ) return true;
		// It has no notes.
		if ( collection.is_throwaway ) return isLast && item.revision >= ( sentOn?.[ `${of}/${id}` ] ?? 0 ) + changes.length;
		try {
			const { docs , given } = await Past.since( page , collection , act.part_of ?? act.action_id , true );
			const now = copy.docs.get( item.uuid ).item;
			const own = ( docs.find( ( { uuid } ) => uuid === item.uuid )?.notes ?? [] ).filter( ( { action , right , by } ) => action === act.action_id && !right && ( by ?? page.me.id ) === page.me.id );
			if ( own.length < changes.length ) return false;
			const notes = await copy.openNotes( now , own , copy.proofsOf( given ) );
			return notes.filter( ( { revision , isDoubtful } ) => !isDoubtful || isLast && revision === item.revision ).length >= changes.length;
		} catch ( error ) {
			if ( !( error instanceof HostError ) || this.isLost( error ) ) throw error;
			console.warn( error );
			return false;
		}
	},

	// isThere says whether a doc has already what a change would make of it.
	isThere( copy , doc , { verb , input } ) {
		if ( verb === "docs.delete" ) return doc.item.deleted === true;
		if ( !copy.isThere( doc ) || copy.isBroken( doc ) || input.delete_at !== undefined ) return false;
		const data = copy.dataOf( doc );
		try { return Fields.plain( Fields.change( verb , input , data ).data ) === Fields.plain( data ); } catch { return false; }
	},

	// sent notes that the host can have it from now on.
	sent( entry ) {
		return Object.assign( entry , { wasSent: true , sentAt: entry.sentAt ?? Date.now() } );
	},

	entryOf( page , kind , act , once ) {
		this.last = Math.max( this.last + 1 , Date.now() );
		const { action_id , part_of , view , label } = act;
		return { once , order: this.last , at: new Date().toISOString() , kind , state: "sending" , tab: this.tab , wasSent: false , tried: 0 , account: page.me.id , who: page.me.name , instance: page.instance.id , app: { id: page.app.id , name: page.app.name } , path: page.start || "/" , ...page.main && { main: page.main.me.id } , key: page.collections[ 0 ]?.id , act: { action_id , part_of , view , label } , changes: [] , questions: [] };
	},

	// remember notes what each doc was for whoever makes the change. Later changes of the same doc
	// in it build on the earlier ones.
	async remember( page , entry ) {
		const views = new Map();
		for ( const of of new Set( entry.changes.map( ( change ) => change.of ) ) ) views.set( of , await this.viewOf( page , page.collections.find( ( { id } ) => id === of ) ) );
		for ( const change of entry.changes ) {
			const collection = page.collections.find( ( { id } ) => id === change.of );
			const view = views.get( collection.id );
			const known = view.find( change.id );
			if ( known || change.verb === "docs.create" ) this.note( entry , change , known?.item.revision );
			if ( known ) change.before = view.dataOf( known );
			else change.before = change.verb === "docs.create" || view.isGone( change.id ) || view.isComplete ? null : undefined;
			// Nothing is known otherwise.
			try { view.make( change , entry.at ); } catch { /* The host says what is wrong with it. */ }
			const made = view.find( change.id );
			change.name = Fields.nameOf( made ? view.dataOf( made ) : change.before ?? change.input.data ?? change.input.fields ?? {} , collection.name_field );
		}
	},

	// note keeps the revision that a doc has when an entry is sent, by which hasLanded sees whether
	// the doc has the entry already.
	note( entry , { of , id } , revision = 0 ) {
		( entry.sentOn ??= {} )[ `${of}/${id}` ] ??= revision;
	},

	// hasLanded says so for what was sent and has no answer yet. A read can be faster than that.
	hasLanded( { wasSent , sentOn } , { of , id } , view ) {
		return wasSent && view.known( id )?.item.revision > sentOn?.[ `${of}/${id}` ];
	},

	// hand leaves it to be sent later. It gives what the docs will be, as far as that is known.
	async hand( page , entry ) {
		// What was sent once can have been saved, and then nothing here can be wrong with it.
		const results = await this.predict( page , entry );
		entry.state = "waiting";
		await this.keep( page , entry );
		this.entries.set( entry.once , entry );
		const touched = this.touchedBy( entry );
		this.tell( { app: page.app.id , touched } );
		// The host says so for the ones it saves. This one it does not know yet.
		this.freshen( page , touched );
		if ( !Away.isAway ) this.sendSoon();
		return results;
	},

	// keep writes one down, and says so if there is no room.
	async keep( page , entry , others = [] ) {
		const size = [ ...this.entries.values() ].reduce( ( sum , { size = 0 } ) => sum + size , 0 );
		const fits = entry.wasSent || size < ( page.offline?.max_size ?? Infinity );
		// One that the host can have stays in this tab at least.
		if ( fits && await this.writeAll( [ entry , ...others ] ) || entry.wasSent ) return;
		throw Docs.failure( 507 , "storage_full" , Text.get( "waiting.no_room" ) );
	},

	async predict( page , entry ) {
		const views = new Map();
		const results = [];
		for ( const [ index , change ] of entry.changes.entries() ) {
			const collection = page.collections.find( ( { id } ) => id === change.of );
			if ( !views.has( collection.id ) ) views.set( collection.id , await this.viewOf( page , collection ) );
			const view = views.get( collection.id );
			try {
				const { verb , input , before } = change;
				const made = view.make( change , entry.at );
				// What was sent once can be in the doc already, and must not count twice in the answer.
				if ( entry.wasSent && before !== undefined ) Object.assign( made , Fields.change( verb , input , before ?? {} ).more );
				results.push( { ...made , waiting: true } );
			} catch ( error ) {
				// The host is there, and knows a doc that this browser never saw.
				if ( entry.wasSent || !Away.isAway && this.isLost( error ) ) {
					results.push( { id: change.id , waiting: true } );
					continue;
				}
				if ( error instanceof HostError ) error.details.index = index;
				throw error;
			}
		}
		return results;
	},

	// isBehind says whether something that waits is about one of the same docs.
	isBehind( entry ) {
		const docs = this.docsOf( entry );
		return [ ...this.entries.values() ].some( ( one ) => one !== entry && one.state === "waiting" && !docs.isDisjointFrom( this.docsOf( one ) ) );
	},

	docsOf( { account , changes } ) {
		return new Set( changes.map( ( { of , id } ) => `${account}/${of}/${id}` ) );
	},

	// isSaved is for a change that the host has. It can be taken back later without the host.
	isSaved( page , entry , results = null , written = Promise.resolve() ) {
		written.then( () => this.remove( entry ) );
		this.entries.delete( entry.once );
		const name = entry.act.part_of ?? entry.act.action_id;
		// Somebody else made it a moment before, so it did not begin with this change.
		for ( const [ index , change ] of entry.changes.entries() ) if ( change.before === null && results?.[ index ]?.created === false ) change.before = undefined;
		page.saved ??= new Map();
		page.saved.set( name , [ ...page.saved.get( name ) ?? [] , entry ] );
		if ( page.saved.size > this.MOST_SAVED ) page.saved.delete( page.saved.keys().next().value );
		// The next look without the host has it.
		if ( results ) this.learn( page , entry , entry.changes , results ).catch( ( error ) => console.warn( error ) );
	},

	async learn( page , { at , account } , changes , results ) {
		const lost = new Map();
		for ( const [ index , change ] of changes.entries() ) {
			const collection = page.collections.find( ( { id } ) => id === change.of );
			if ( !collection || !this.keeps( page , collection ) || !await Docs.isPlain( page , collection ) ) continue;
			const seen = Docs.seen( page , collection );
			if ( results[ index ]?.revision ) await seen.learn( change , results[ index ] , { at , account } );
			else if ( change.verb === "docs.delete" ) seen.drop( change.id );
			else seen.lose( change.id );
			if ( seen.isLost( change.id ) ) lost.set( collection , ( lost.get( collection ) ?? new Set() ).add( change.id ) );
		}
		// Others changed these too, so only the host knows what is in them now.
		if ( !Away.isAway ) for ( const [ collection , ids ] of lost ) await this.statesOf( page , collection , [ ...ids ] );
	},

	// Looking.

	// read answers a page that looks at docs, with the host or without it.
	async read( page , collection , verb , input , work ) {
		if ( !this.keeps( page , collection ) ) return work();
		// An update of the host is over soon.
		if ( Away.isAway && Away.isUpdating ) await Away.until( null , Math.max( 0 , Away.since + Updating.QUIET - Date.now() ) );
		const isLate = await this.isLate( page , collection );
		let known = null;
		// A doc that waits is not at the host yet, so its word that there is none is not the last.
		const isTooEarly = ( error ) => isLate && this.LOOKS.has( verb ) && error?.code === "not_found";
		if ( !Away.isAway ) {
			try {
				const found = await Away.race( work );
				const error = found?.envelope?.error;
				if ( !error || !Away.isLost( error ) || !await Away.check() ) {
					if ( !isLate || !found || error && !isTooEarly( error ) || !this.LOOKS.has( verb ) ) return found;
					known = found;
				}
			} catch ( error ) {
				if ( isTooEarly( error ) ) known = { error };
				else {
					if ( !this.isLost( error ) || !await Away.check() ) throw error;
					// It was right to ask, and then the host went.
					if ( Away.isUpdating && Date.now() - Away.since < Updating.QUIET ) return this.read( page , collection , verb , input , work );
				}
			}
		}
		if ( !this.LOOKS.has( verb ) ) throw this.offline();
		let result;
		let problem = null;
		try { result = await this.lookAt( page , collection , verb , input ); } catch ( error ) { problem = error; }
		// All of it was sent since, so the host knows more than both of the answers.
		if ( known && !Away.isAway && !this.waitsIn( page , collection ) ) return work();
		if ( !problem ) return { result };
		// The answer of the host is without what waits, and better than none.
		if ( !known || !this.isLost( problem ) ) throw problem;
		if ( known.error ) throw known.error;
		return known;
	},

	// isLate says whether the host does not have what this browser changed in a collection. It
	// gives the sending a moment.
	async isLate( page , collection ) {
		const waits = () => this.waitsIn( page , collection );
		if ( !waits() || Away.isAway ) return waits();
		if ( this.restUntil < Date.now() && !this.isHeld ) {
			clearTimeout( this.timer );
			await Promise.race( [ this.send().catch( () => {} ) , this.rest( this.PATIENCE ) ] );
		}
		return waits();
	},

	// waitsIn is without what waits behind something that was refused, which can be for days.
	waitsIn( page , { id } ) {
		return this.due().some( ( { account , changes } ) => account === page.me.id && changes.some( ( { of } ) => of === id ) );
	},

	async lookAt( page , collection , verb , input ) {
		const view = await this.viewOf( page , collection );
		// A list with nothing in it would say that there is nothing.
		if ( !view.isComplete && view.from.docs.size === 0 && view.made.size === 0 ) throw this.offline();
		const more = { offline: true , complete: view.isComplete };
		try {
			return { ...await Docs[ verb.slice( "docs.".length ) ]( page , collection , input , view ) , ...more };
		} catch ( error ) {
			// The host may know such a doc.
			if ( error.code === "not_found" && !view.isComplete && !view.isGone( input.id ) ) throw this.offline();
			throw error;
		}
	},

	// viewOf gives the docs of a collection as this browser knows them, with what waits.
	async viewOf( page , collection ) {
		const isPlain = await Docs.isPlain( page , collection );
		const from = isPlain ? Docs.seen( page , collection ) : Docs.copy( page , collection );
		await from.load();
		if ( !isPlain ) {
			// What this tab knows of keys and lists is enough, if there is something.
			try { await from.open(); } catch ( error ) { if ( !from.keys || !this.isLost( error ) ) throw error; }
		}
		const view = new Looked( from , collection , page.me.id );
		const mine = [ ...this.entries.values() ].filter( ( { state , account } ) => state === "waiting" && account === page.me.id );
		for ( const entry of this.sorted( mine ) ) {
			const { changes , at } = entry;
			for ( const change of changes ) {
				if ( change.of !== collection.id || this.hasLanded( entry , change , view ) ) continue;
				try { view.make( { ...change , input: { ...change.input , base_revision: undefined } } , at ); } catch ( error ) { console.debug( error ); }
			}
		}
		return view;
	},

	sorted( entries ) {
		return [ ...entries ].sort( ( one , other ) => one.order - other.order );
	},

	// Lambdas that start later.

	// answer gives the envelope for a call that waits.
	async answer( page , request ) {
		try {
			return { status: 200 , request_id: Transport.newId() , result: await this.startLater( page , { ...request , input: Docs.read( request.input ) } ) };
		} catch ( error ) {
			return Docs.failed( page , error , false );
		}
	},

	async startLater( page , { input , ...act } ) {
		const { later , docs , ...rest } = input;
		if ( Device.isShared ) throw Docs.failure( 409 , "cannot_wait" , "A shared computer keeps no calls for later." );
		const lambda = page.lambdas.find( ( { name } ) => name === rest.lambda || name === `${page.repo}/${rest.lambda}` );
		if ( !lambda ) throw Docs.failure( 403 , "not_listed" , `This page or lambda does not list ${rest.lambda}.` );
		const parts = Fields.list( { docs: docs ?? [] } , "docs" ).map( ( part ) => Docs.readPart( page , lambda , part ) );
		// The keys would have to be kept for it.
		for ( const { collection } of parts ) if ( !await Docs.isPlain( page , collection ) ) throw this.keyed();
		// The host opens these by itself, and a job can be found again by what it is for.
		rest.about ??= Docs.aboutOf( parts );
		const entry = this.entryOf( page , "start" , act , Transport.newId() );
		if ( !entry.key ) throw Docs.failure( 409 , "cannot_wait" , "A page without collections cannot leave a call for later." );
		Object.assign( entry , { input: rest , reads: parts.map( ( { collection } ) => collection.name ) , name: rest.lambda , state: "waiting" } );
		await this.keep( page , entry );
		this.entries.set( entry.once , entry );
		this.tell();
		if ( !Away.isAway ) this.sendSoon();
		return { waiting: true };
	},

	keyed() {
		return Docs.failure( 409 , "cannot_wait" , "A call with end-to-end docs cannot wait." );
	},

	// Sending.

	sendSoon( wait = 0 ) {
		clearTimeout( this.timer );
		if ( Maintenance.isOn ) return;
		const rest = Math.max( wait , this.restUntil - Date.now() );
		this.timer = setTimeout( () => this.send().catch( ( error ) => console.error( error ) ) , rest );
	},

	// send sends all that waits. One tab does it at a time. If that one closes, the next goes on.
	send() {
		this.isAgain = true;
		this.sending ??= navigator.locks.request( this.NAME , async () => {
			while ( this.isAgain && !this.isHeld ) {
				this.isAgain = false;
				await this.load();
				await this.sendAll();
			}
		}).finally( () => {
			this.sending = null;
			this.pages.clear();
			// Something came after the last look.
			if ( this.isAgain && !this.isHeld ) this.sendSoon();
			// Others look again after that, and would answer for ever if nothing happened.
			if ( this.hasNews ) this.tell(); else this.show();
			this.hasNews = false;
		});
		return this.sending;
	},

	placeOf( { path , account } ) {
		return `${account} ${path}`;
	},

	// due gives what can be sent, the oldest first. Behind one that was refused, or whose page
	// cannot send now, changes of the same docs wait with it.
	due( stopped = new Set() ) {
		const held = new Set();
		return this.sorted( this.entries.values() ).filter( ( entry ) => {
			const docs = this.docsOf( entry );
			if ( entry.state === "waiting" && docs.isDisjointFrom( held ) && !stopped.has( this.placeOf( entry ) ) ) return true;
			if ( [ "waiting" , "refused" , "old" ].includes( entry.state ) ) for ( const doc of docs ) held.add( doc );
			return false;
		});
	},

	async sendAll() {
		// How many answers got lost, one after the other, and how many entries go at once.
		let lost = 0;
		let most = this.AT_ONCE;
		// Pages that cannot send now. What waits for others goes on.
		const stopped = new Set();
		for ( ;; ) {
			const due = this.due( stopped );
			if ( due.length === 0 || this.isHeld ) return;
			const [ first ] = due;
			const part = [];
			let count = 0;
			let size = 0;
			for ( const entry of due ) {
				if ( entry.path !== first.path || entry.account !== first.account || entry.kind !== first.kind ) break;
				count += entry.changes.length;
				size += entry.size ?? 0;
				// Calls go one by one.
				if ( part.length === ( first.kind === "start" ? 1 : most ) || part.length > 0 && ( count > this.MOST_CHANGES || size > this.MOST_SIZE ) ) break;
				part.push( entry );
			}
			try {
				const page = await this.pageFor( first );
				if ( first.kind === "start" ) await this.sendStart( page , first ); else await this.sendPart( page , part );
				lost = 0;
				this.held.delete( this.placeOf( first ) );
				most = Math.min( most * 2 , this.AT_ONCE );
			} catch ( error ) {
				if ( this.isLost( error ) ) {
					// It begins again by itself if the host is away, and soon if only one answer got lost.
					if ( !await Away.check() ) await this.rest( Math.min( this.PATIENCE * 2 ** lost++ , this.LONGEST ) );
					continue;
				}
				// The host takes nothing now. All of it goes once that is over.
				if ( Maintenance.heard( error ) ) return;
				// Nobody is signed in any more, or somebody else. It goes on when the person is back.
				// An answer that makes no sense stops only its own page too.
				const isSense = error instanceof HostError;
				if ( !isSense ) console.error( error );
				if ( !isSense || this.HOLDS.has( error.code ) ) {
					stopped.add( this.placeOf( first ) );
					this.held.set( this.placeOf( first ) , isSense ? error : Docs.failure( 500 , "cannot_send" , "Something went wrong in this browser." ) );
					this.restUntil = Date.now() + this.LONGEST;
					this.sendSoon();
					continue;
				}
				// One of them can be the reason, or all of them together are too much.
				if ( part.length > 1 && ![ 429 , 503 ].includes( error.status ) ) most = Math.ceil( part.length / 2 );
				else if ( this.isPassing( error ) ) await this.pass( first , error );
				else await this.stop( first , "refused" , error );
			}
		}
	},

	// isPassing says whether the same can work a moment later.
	isPassing( { status , code } ) {
		return [ 429 , 503 ].includes( status ) || [ "timed_out" , "still_running" ].includes( code );
	},

	rest( time ) {
		return new Promise( ( resolve ) => { setTimeout( resolve , time ); } );
	},

	// pageFor gives a page with which an entry can be sent.
	async pageFor( entry ) {
		const { path , account , main = account } = entry;
		const { current } = Page;
		if ( current && !current.link && !current.past && !current.isLeaving && ( current.start || "/" ) === path ) {
			const found = Sides.all( current ).find( ( { me } ) => me.id === account );
			if ( found ) return found;
		}
		const place = this.placeOf( entry );
		if ( !this.pages.has( place ) ) {
			let page = await Away.race( () => Page.openApart( path , main ) ).catch( async ( error ) => {
				if ( error.code !== "other_account" ) throw error;
				// The person was moved, and so are their docs.
				const found = await Away.race( () => Carrying.follow( entry ) );
				if ( !found ) throw error;
				await this.write( entry );
				return found;
			});
			if ( page.address ) throw Docs.failure( 404 , "app_moved" , "The app has another address now." );
			// It was made in an instance that is linked with the one where the page was open.
			if ( main !== account ) page = page.sides.find( ( { me } ) => me.id === account );
			if ( !page ) throw Docs.failure( 403 , "not_allowed" , "The instances are not linked any more." );
			this.pages.set( this.placeOf( entry ) , page );
		}
		return this.pages.get( this.placeOf( entry ) );
	},

	// sendPart sends some entries of one page in one request. Each is saved by itself.
	async sendPart( page , part ) {
		const known = await this.ask( page , part.filter( ( { wasSent } ) => wasSent ).map( ( entry ) => ( { entry , changes: [] } ) ) );
		const states = await this.newest( page , part );
		const batches = [];
		// The state of each sealed doc after what is sent before, for the ones after it.
		const now = new Map();
		for ( const entry of part ) {
			const isDone = known.get( entry )?.error?.code === "already_saved";
			if ( isDone && !await this.isShown( page , entry ) ) return;
			if ( known.get( entry )?.error?.code === "cannot_tell" ) {
				await this.stop( entry , "old" );
				// Later changes of the same docs were made on top of it.
				return;
			}
			try {
				batches.push( await this.settle( page , entry , states , now , isDone ) );
			} catch ( error ) {
				if ( !( error instanceof HostError ) ) {
					// Whatever is wrong with it, the others can go.
					console.error( error );
					await this.stop( entry , "refused" , { code: "cannot_send" } );
					break;
				}
				if ( this.isLost( error ) || this.isPassing( error ) || this.HOLDS.has( error.code ) ) throw error;
				await this.failed( page , entry , error );
				break;
			}
		}
		const sent = batches.filter( ( { changes } ) => changes.length > 0 );
		// Somebody can have left one out meanwhile, and the others were worked out on top of it.
		if ( batches.some( ( { entry } ) => this.entries.get( entry.once ) !== entry ) ) return;
		if ( !await this.claim( sent ) ) {
			await this.load();
			return;
		}
		const answers = await this.ask( page , sent );
		const touched = new Map();
		const passing = [];
		for ( const { entry , questions , made , others = [] } of batches ) {
			const answer = answers.get( entry );
			if ( answer?.error && answer.error.code !== "already_saved" ) {
				const error = new HostError( answer.status , answer.error );
				if ( this.isPassing( error ) ) passing.push( error );
				else await this.failed( page , entry , error );
				continue;
			}
			if ( answer?.error && !await this.isShown( page , entry ) ) continue;
			if ( answer?.results ) for ( const [ at , { item , collection } ] of made.entries() ) if ( item ) Docs.copy( page , collection ).learn( item , answer.results[ at ] );
			if ( answer?.results ) {
				const plain = [ ...made.entries() ].filter( ( [ , { isPlain } ] ) => isPlain );
				this.learn( page , entry , plain.map( ( [ , { change } ] ) => change ) , plain.map( ( [ at ] ) => answer.results[ at ] ) ).catch( ( error ) => console.warn( error ) );
			}
			for ( const change of others ) change.before = undefined;
			for ( const { collection , id } of entry.changes ) touched.set( collection , ( touched.get( collection ) ?? new Set() ).add( id ) );
			await this.finish( page , entry , questions );
		}
		this.tellPage( page , touched );
		if ( passing.length === 0 ) {
			this.passed = 0;
			return;
		}
		// Once for all of them, and as long as the slowest needs.
		passing.sort( ( one , other ) => other.retryAfter - one.retryAfter );
		const [ { entry: first } ] = sent;
		await this.pass( answers.get( first ).error && this.entries.get( first.once ) === first ? first : null , passing[ 0 ] );
	},

	// ask sends batches and gives the answer to each, by its entry. Only an empty one, which asks
	// whether the host has it, says how long ago it was sent. That is right also if the clock of the browser is wrong.
	async ask( page , batches ) {
		if ( batches.length === 0 ) return new Map();
		// What a page calls something can say what is in a doc.
		const isPlain = await Page.isAllPlain( page );
		const { items } = await this.within( page , "docs.waited" , { batches: batches.map( ( { entry: { once , sentAt , act: { label , ...act } } , changes , keepsAll } ) => ( { ...act , ...isPlain && label && { label } , ...keepsAll && { keeps_all: true } , once: { id: once , ...changes.length === 0 && sentAt && { age: Math.max( 0 , Math.round( ( Date.now() - sentAt ) / 1000 ) ) } } , changes } ) ) } );
		return new Map( batches.map( ( { entry } , at ) => [ entry , items[ at ] ] ) );
	},

	// within asks the host no longer than until it is away. All tabs wait for the one that sends.
	within( page , verb , input ) {
		return Away.race( () => Docs.ask( page , verb , input ) );
	},

	// newest gets the docs that some entries are about, as they are now.
	async newest( page , part ) {
		const wanted = new Map();
		for ( const { changes } of part ) for ( const { of , id } of changes ) wanted.set( of , ( wanted.get( of ) ?? new Set() ).add( id ) );
		const states = new Map();
		await Promise.all( [ ...wanted ].map( async ( [ of , ids ] ) => {
			const collection = page.collections.find( ( { id } ) => id === of );
			if ( !collection ) throw Docs.failure( 404 , "not_found" , "The collection is gone." );
			for ( const [ id , state ] of await this.statesOf( page , collection , [ ...ids ] ) ) states.set( `${of}/${id}` , state );
		}));
		return states;
	},

	// statesOf gives { data , revision } for each doc that is there.
	async statesOf( page , collection , ids ) {
		const copy = Docs.copy( page , collection );
		const states = new Map();
		if ( await Docs.isPlain( page , collection ) ) {
			for ( let at = 0; at < ids.length; at += Docs.MOST ) {
				const { items } = await this.within( page , "docs.get" , { collection: collection.name , ids: ids.slice( at , at + Docs.MOST ) } );
				if ( items.some( ( { sealed } ) => sealed ) ) copy.hasSealed = true;
				if ( this.keeps( page , collection ) ) await Docs.seen( page , collection ).keep( items );
				for ( const { id , revision , data } of items ) states.set( id , { data: Docs.read( data ?? {} ) , revision } );
			}
			if ( !copy.hasSealed ) return states;
		}
		for ( let at = 0; at < ids.length; at += Docs.MOST ) await Away.race( () => Docs.fetch( page , collection , ids.slice( at , at + Docs.MOST ) ) );
		for ( const id of ids ) {
			const doc = copy.find( id );
			if ( doc ) states.set( id , { data: copy.dataOf( doc ) , revision: doc.item.revision } );
		}
		return states;
	},

	// settle works out what an entry does to the docs as they are now.
	async settle( page , entry , states , now , isDone ) {
		// The host has it as it was sent, and what was left to ask is written down with it.
		if ( isDone ) return { entry , questions: entry.asked ?? [] , made: [] , isDone , changes: [] };
		const [ changes , questions ] = [ [] , [] ];
		let keepsAll = entry.keepsAll === true;
		const wasThere = entry.changes.map( ( { of , id } ) => states.has( `${of}/${id}` ) );
		entry.sentOn = null;
		for ( const change of entry.changes ) this.note( entry , change , states.get( `${change.of}/${change.id}` )?.revision );
		for ( const change of entry.changes ) {
			const { verb , input , of , id , before } = change;
			const collection = page.collections.find( ( one ) => one.id === of );
			const place = `${of}/${id}`;
			const state = states.get( place );
			const rule = entry.clash ?? collection.clash;
			const found = Clash.settle( { verb , input } , before , state?.data ?? null , rule );
			const about = { collection: collection.name , of , id , name: Fields.nameOf( state?.data ?? before ?? input.data ?? input.fields ?? {} , collection.name_field ) };
			if ( found.isOver || rule === "first" && found.clashes.length > 0 ) keepsAll = true;
			// The answer has an ID of its own, so that it counts once.
			if ( found.is ) questions.push( { ...about , kind: found.is , change: { verb , input } , key: Transport.newId() } );
			const isTold = rule === "first";
			// What is not used is written before the other one, so that the history has both.
			const both = isTold ? found.clashes.flatMap( ( clash ) => Clash.choose( clash , false , { collection: collection.name , id } ) ) : [];
			questions.push( ...found.clashes.map( ( clash ) => ( { ...about , kind: isTold ? "told" : clash.path === "" ? "delete" : "field" , ...clash } ) ) );
			for ( const one of [ ...found.changes , ...both ] ) {
				const next = states.get( place );
				const { base_revision , ...rest } = one.input;
				const made = { verb: one.verb , input: { ...rest , ...next && { base_revision: next.revision } } };
				changes.push( made );
				if ( one.verb === "docs.delete" ) states.delete( place );
				else states.set( place , { data: Fields.change( one.verb , one.input , next?.data ?? {} ).data , revision: ( next?.revision ?? 0 ) + 1 } );
			}
		}
		const read = changes.map( ( { verb , input } ) => Docs.readChange( page , verb , input ) );
		await Sharing.mayPlace( page , read );
		await Away.race( () => Promise.all( read.map( ( { collection } ) => Docs.copy( page , collection ).open() ) ) );
		const made = [];
		for ( const change of read ) {
			const { verb , input , collection } = change;
			// Of such a collection the host has the newest, and this browser no copy.
			if ( await Docs.isPlain( page , collection ) ) made.push( { isPlain: true , collection , entry: { verb , input } , change: { verb , input , of: collection.id , id: change.id } } );
			else made.push( await Away.race( () => Docs.makeOne( page , change , entry.act , now ) ) );
		}
		for ( const { isPlain , collection } of made ) if ( isPlain ) await Away.race( () => Docs.allow( page , collection ) );
		// Of two values that somebody wrote into one field, only the last one is still theirs.
		const isLast = ( { of , id , path , kind } , at ) => path === undefined || !questions.slice( at + 1 ).some( ( one ) => one.of === of && one.id === id && one.path === path && one.kind === kind );
		// Somebody else made one of these docs meanwhile, so it did not begin with this change.
		const others = entry.changes.filter( ( { verb , before } , at ) => before === null && verb !== "docs.create" && wasThere[ at ] );
		return { entry , questions: questions.filter( isLast ) , made , others , isDone , keepsAll , changes: made.map( ( { entry } ) => entry ) };
	},

	// failed is for one that the host did not save. It goes again if a doc changed meanwhile, or
	// who has it, or if the account has newer keys.
	async failed( page , entry , error ) {
		entry.sentOn = null;
		if ( !this.STALE.has( error.code ) || ++entry.tried >= this.TRIES ) return this.stop( entry , "refused" , error );
		await this.rest( Math.random() * this.WAIT * entry.tried );
		for ( const of of new Set( entry.changes.map( ( change ) => change.of ) ) ) {
			const copy = Docs.copy( page , page.collections.find( ( { id } ) => id === of ) );
			if ( error.details.key_number ) await copy.open( true );
			const lists = new Set( entry.changes.filter( ( change ) => change.of === of ).map( ( { id } ) => copy.docs.get( copy.ids.get( id ) )?.item.list?.id ).filter( Boolean ) );
			if ( lists.size > 0 && copy.lists ) await copy.lists.load( copy.ask , [ ...lists ].map( ( id ) => ( { id } ) ) , true );
		}
	},

	// pass waits a while before the same is tried again. One that always takes too long is refused at
	// some time, because it would be in the way of all others.
	async pass( entry , error ) {
		const isBusy = [ 429 , 503 ].includes( error.status );
		if ( entry && !isBusy && ++entry.tried >= this.MOST_LATE ) return this.stop( entry , "refused" , error );
		await this.rest( Math.max( error.retryAfter * 1000 , Math.min( 500 * 2 ** ( isBusy ? this.passed++ : entry?.tried ?? 0 ) , this.LONGEST ) ) );
	},

	// stop is for one that needs a decision before it can go on.
	async stop( entry , state , { code = "" , message = "" } = {} ) {
		if ( this.entries.get( entry.once ) !== entry ) return;
		Object.assign( entry , { state , why: code , said: message } );
		await this.write( entry );
		this.tell();
	},

	// finish is for one that the host has. What two people changed is left as a question.
	async finish( page , entry , questions ) {
		this.hasNews = true;
		if ( questions.length === 0 ) {
			this.isSaved( page , entry );
			return;
		}
		// A later answer about the same field takes the place of this one.
		Object.assign( entry , { state: "asks" , questions } );
		const isOlder = ( one ) => questions.some( ( { of , id , path , kind } ) => one.of === of && one.id === id && one.path === path && one.kind === kind && kind === "field" );
		for ( const other of [ ...this.entries.values() ] ) {
			if ( other === entry || other.state !== "asks" || other.account !== entry.account || !other.questions.some( isOlder ) ) continue;
			other.questions = other.questions.filter( ( one ) => !isOlder( one ) );
			if ( other.questions.length === 0 ) await this.remove( other ); else await this.write( other );
		}
		await this.write( entry );
	},

	async sendStart( page , entry ) {
		// After that it could run a second time.
		if ( entry.sentAt && Date.now() - entry.sentAt > this.KNOWN_FOR ) return this.stop( entry , "old" );
		for ( const name of entry.reads ?? [] ) {
			const collection = page.collections.find( ( one ) => one.name === name );
			if ( !collection || !await Docs.isPlain( page , collection ) ) throw this.keyed();
		}
		if ( !await this.claim( [ { entry } ] ) ) {
			await this.load();
			return;
		}
		const answer = await Away.race( () => Page.send( page , { verb: "lambdas.start" , input: entry.input , idempotency_key: entry.once , ...entry.act } ) );
		if ( answer.error ) throw new HostError( answer.status , answer.error );
		this.hasNews = true;
		await this.remove( entry );
	},

	// Decisions.

	// drop leaves a change out, if the host cannot have it.
	async drop( once ) {
		const entry = this.entries.get( once );
		if ( entry && !await this.undo( [ entry ] ) ) throw Docs.failure( 409 , "being_sent" , Text.get( "waiting.being_sent" ) );
	},

	// undo takes some off the list, all of them or none, and gives whether it did.
	async undo( entries ) {
		if ( !await this.take( entries ) ) return false;
		for ( const entry of [ ...entries ].reverse() ) await this.rebase( entry );
		this.tell();
		for ( const entry of entries ) if ( this.isOf( entry , Page.current ) ) this.tellPage( Page.current , this.touchedBy( entry ) );
		if ( !Away.isAway ) this.sendSoon();
		return true;
	},

	// rebase takes what one change did out of what later ones have as the state before them. They
	// were made on top of it, and on top of each other.
	async rebase( gone ) {
		const states = new Map();
		for ( const { of , id , before } of gone.changes ) if ( !states.has( `${of}/${id}` ) ) states.set( `${of}/${id}` , before );
		const changed = [];
		for ( const later of this.sorted( this.entries.values() ) ) {
			if ( later.order < gone.order || later.account !== gone.account || later.state !== "waiting" || later.wasSent ) continue;
			let isOther = false;
			for ( const change of later.changes ) {
				const place = `${change.of}/${change.id}`;
				if ( !states.has( place ) ) continue;
				isOther = true;
				change.before = states.get( place );
				try {
					if ( change.before !== undefined ) states.set( place , change.verb === "docs.delete" ? null : Fields.change( change.verb , change.input , change.before ?? {} ).data );
				} catch ( error ) {
					console.debug( error );
				}
			}
			if ( isOther ) changed.push( later );
		}
		await this.writeAll( changed );
	},

	// again sends one that was refused, or that is too old to know whether the host has it.
	async again( once ) {
		const entry = this.entries.get( once );
		if ( !entry ) return;
		const isOld = entry.state === "old";
		const before = { ...entry };
		Object.assign( entry , { state: "waiting" , why: "" , tried: 0 } );
		// A change that was refused goes with the same ID, because an earlier try can have saved it. One
		// that is too old to tell is a new change now, and so is a call, whose answer said no.
		if ( isOld || entry.kind === "start" ) {
			this.entries.delete( once );
			Object.assign( entry , { once: Transport.newId() , isKept: false , wasSent: false , sentAt: undefined , at: new Date().toISOString() } );
			this.entries.set( entry.once , entry );
		}
		const isWritten = await this.writeAll( [ entry ] , entry.once === once ? [] : [ once ] );
		if ( !isWritten && entry.once !== once && !before.isLoose ) {
			// The old one is still written down, and both would be sent.
			this.entries.delete( entry.once );
			this.entries.set( once , Object.assign( entry , before ) );
			this.tell();
			throw Docs.failure( 507 , "storage_full" , Text.get( "waiting.no_room" ) );
		}
		this.tell();
		if ( !Away.isAway ) this.sendSoon();
	},

	// choose answers one question. With `isMine` it is what this person wrote.
	async choose( once , question , isMine ) {
		const entry = this.entries.get( once );
		if ( !entry ) return;
		const { kind , of , id , path , collection: name , change } = question;
		const place = { collection: name , id };
		const page = await this.pageFor( entry );
		// Somebody can have changed it again, and then that is what is kept.
		await this.renew( page , [ question ] );
		const act = { action_id: Transport.newId() , view: entry.act.view , label: entry.act.label };
		const run = async ( verb , input , idempotency_key ) => {
			const envelope = await Docs.answer( page , { verb , input , idempotency_key , ...act } );
			// It was sent before, sealed in another way.
			if ( idempotency_key && [ "other_request" , "already_saved" ].includes( envelope.error?.code ) ) return;
			if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
		};
		// All questions about a doc that is gone have the same answer.
		const isSame = kind === "gone" ? ( one ) => one.kind === "gone" && one.of === of && one.id === id : ( one ) => one.kind === kind && one.of === of && one.id === id && one.path === path;
		const others = kind === "gone" ? this.sorted( this.entries.values() ).filter( ( one ) => one.account === entry.account && one.questions.some( isSame ) ) : [ entry ];
		if ( kind === "gone" ) {
			if ( isMine ) {
				let changes = others.flatMap( ( other ) => other.questions.filter( isSame ) ).map( ( { key , change: { verb , input } } ) => ( { verb , key , input: { ...input , base_revision: undefined } } ) );
				const isThere = ( await this.newest( page , [ { changes: [ { of , id } ] } ] ) ).has( `${of}/${id}` );
				try {
					// An earlier try can have come this far.
					if ( !isThere ) await run( "docs.restore" , place );
				} catch ( error ) {
					if ( ![ "not_found" , "gone_for_good" ].includes( error.code ) ) throw error;
					// It is not in the trash either, so it is made anew from what this browser had.
					const { before } = others[ 0 ].changes.find( ( one ) => one.of === of && one.id === id );
					const data = changes.reduce( ( data , { verb , input } ) => Fields.change( verb , input , data ).data , before ?? {} );
					changes = [ { verb: "docs.create" , input: { ...place , data } } ];
				}
				try {
					for ( const one of changes ) await run( one.verb , one.input , one.key );
				} catch ( error ) {
					// It is still there for others and not for this person, who gets one of their own.
					if ( error.code !== "id_taken" || changes[ 0 ].verb !== "docs.create" ) throw error;
					await run( "docs.create" , { ...changes[ 0 ].input , id: undefined } , question.key );
				}
			}
		} else if ( kind === "delete" || kind === "field" ) {
			const changes = Clash.choose( question , isMine , place );
			if ( changes.length > 0 ) await run( "docs.batch" , { changes , keeps_all: true } );
		} else if ( kind === "taken" && isMine ) {
			await run( change.verb , { ...change.input , id: undefined } , question.key );
		}
		for ( const other of others ) {
			other.questions = other.questions.filter( ( one ) => !isSame( one ) );
			if ( other.questions.length === 0 ) await this.remove( other ); else await this.write( other );
		}
		this.tell();
		this.tellPage( page , new Map( [ [ name , new Set( [ id ] ) ] ] ) );
	},

	// renew brings the other value in some questions up to date.
	async renew( page , questions ) {
		const fields = questions.filter( ( { kind } ) => kind === "field" || kind === "told" );
		if ( Away.isAway || fields.length === 0 ) return;
		const states = await this.newest( page , [ { changes: fields } ] );
		for ( const question of fields ) {
			const state = states.get( `${question.of}/${question.id}` );
			const path = Fields.path( question.path , "path" );
			if ( state && !Back.isBlocked( state.data , path ) ) question.theirs = Fields.get( state.data , path );
		}
	},

	// Taking back.

	// lastOf gives what a page did last that waits here. All of one action goes together. `isSent`
	// says that the host can have a part of it, and then only the host can take it back.
	lastOf( page ) {
		const all = this.sorted( this.entries.values() ).filter( ( { app , account , state , kind , isBack } ) => !isBack && kind === "docs" && state === "waiting" && app.id === page.app.id && account === page.me.id );
		const last = all.at( -1 );
		// With the host there, one that is held behind something else is not the last thing that was done.
		if ( !last || !Away.isAway && !this.due().includes( last ) ) return null;
		const name = this.actionOf( last );
		const together = all.filter( ( one ) => this.actionOf( one ) === name );
		return { isSent: together.some( ( { wasSent } ) => wasSent ) , action: name , entries: together , at: last.at , order: last.order , label: last.act.label , name: last.changes.at( -1 ).name , view: last.act.view };
	},

	// markBack notes that an action takes another one back. It is no step of its own then.
	async markBack( action ) {
		const back = [ ...this.entries.values() ].filter( ( entry ) => this.actionOf( entry ) === action );
		for ( const entry of back ) entry.isBack = true;
		await this.writeAll( back );
	},

	hasBack( page ) {
		return this.ofApp( page ).some( ( { state , isBack } ) => isBack && state === "waiting" );
	},

	// waitingOf gives what waits of an action, or null if the host can have it.
	waitingOf( action ) {
		const all = this.sorted( this.entries.values() ).filter( ( entry ) => this.actionOf( entry ) === action );
		return all.length > 0 && all.every( ( { state , wasSent } ) => state === "waiting" && !wasSent ) ? all : null;
	},

	actionOf( { act: { part_of , action_id } } ) {
		return part_of ?? action_id;
	},

	async redo( page , entries ) {
		try {
			for ( const entry of entries ) {
				this.last = Math.max( this.last + 1 , Date.now() );
				// Nothing is sent before all of it is there.
				Object.assign( entry , { order: this.last , state: "waiting" } );
				// The docs can be other ones now.
				await this.remember( page , entry );
				this.entries.set( entry.once , entry );
			}
			await this.keep( page , entries[ 0 ] , entries.slice( 1 ) );
		} catch ( error ) {
			for ( const { once } of entries ) this.entries.delete( once );
			throw error;
		}
		for ( const entry of entries ) this.tellPage( Page.current , this.touchedBy( entry ) );
		this.tell();
		if ( !Away.isAway ) this.sendSoon();
	},

	touchedBy( { changes } ) {
		const touched = new Map();
		for ( const { collection , id } of changes ) touched.set( collection , ( touched.get( collection ) ?? new Set() ).add( id ) );
		return touched;
	},

	// backOf gives the changes that take a saved one back, or null if that needs the host. That is
	// also so if somebody changed the same since, because the host asks about it.
	async backOf( page , entries ) {
		const back = [];
		const states = new Map();
		for ( const { verb , input , of , id , before } of entries.flatMap( ( { changes } ) => changes ).reverse() ) {
			const collection = page.collections.find( ( one ) => one.id === of );
			if ( !collection || before === undefined || verb === "docs.delete" ) return null;
			const doc = `${of}/${id}`;
			if ( !states.has( doc ) ) {
				const view = await this.viewOf( page , collection );
				const known = view.find( id );
				states.set( doc , known ? view.dataOf( known ) : null );
			}
			const now = states.get( doc );
			if ( !now ) return null;
			const place = { collection: collection.name , id };
			const after = Fields.change( verb , input , before ?? {} ).data;
			if ( before === null ) {
				if ( Fields.plain( now ) !== Fields.plain( after ) ) return null;
				back.push( { verb: "docs.delete" , input: place } );
				states.set( doc , null );
				continue;
			}
			const { data , clashes } = Back.take( Back.changesOf( verb , input , before , after ).reverse() , true , now );
			if ( clashes.length > 0 ) return null;
			states.set( doc , data );
			const paths = Clash.pathsOf( "docs.replace" , {} , now , data );
			if ( paths.length === 0 ) continue;
			// A number goes back by as much as it went, whatever others add meanwhile.
			if ( verb === "docs.add_to_number" ) back.push( { verb , input: { ...place , field: input.field , by: -Number( Fields.digits( input.by ) ) || 0 } } );
			else back.push( ...Clash.write( place , paths.map( ( path ) => ( { path , own: Fields.get( data , path ) } ) ) ) );
		}
		return back.length > 0 ? back : null;
	},

	// Telling.

	// tell says to this tab and the others that something changed here.
	tell( more = {} ) {
		this.show();
		this.channel?.postMessage( more );
	},

	// freshen has what a page watches read again.
	freshen( page , touched ) {
		if ( !Page.isShown( page ) || page.past ) return;
		for ( const [ collection , ids ] of touched ) Frame.tell( { event: "fresh" , collection , all: false , ids: [ ...ids ] } );
	},

	show() {
		WaitingPanel.show();
		const page = Page.current;
		if ( page && !page.link ) Frame.tell( { event: "online" , isOnline: !Away.isAway , waiting: this.ofApp( page ).length } );
	},

	ofApp( page ) {
		return this.sorted( this.entries.values() ).filter( ( entry ) => entry.state !== "sending" && this.isOf( entry , page ) );
	},

	isOf( { app , account } , page ) {
		return Boolean( page ) && app.id === page.app.id && Sides.all( page ).some( ( { me } ) => me.id === account );
	},

	// all gives what waits of every app and account that this browser can open, first that of the
	// page. An app that does not open any more could show nothing of its own.
	all() {
		const page = Page.current;
		if ( !this.isHere || page?.link ) return [];
		const own = page ? this.ofApp( page ) : [];
		return [ ...own , ...this.sorted( this.entries.values() ).filter( ( entry ) => entry.state !== "sending" && !own.includes( entry ) ) ];
	},

	// mayGo asks before an app opens at an address of its own while something waits for it here. It
	// cannot be sent from here, and is not known there.
	async mayGo( isIts ) {
		await this.load();
		const count = [ ...this.entries.values() ].filter( isIts ).length;
		return count === 0 || Ask.show( Text.get( "waiting.moved_heading" ) , Text.get( "waiting.moved" , { count } ) , Text.get( "waiting.moved_go" ) , Text.get( "waiting.moved_show" ) );
	},

	// tellPage lets a page look again at docs that are not what it was told.
	tellPage( page , touched ) {
		if ( !page || !Page.isShown( page ) || page.past ) return;
		this.freshen( page , touched );
		const docs = [ ...touched ].flatMap( ( [ collection , ids ] ) => [ ...ids ].map( ( id ) => ( { collection , id , deleted: false } ) ) );
		if ( page.hears && docs.length > 0 ) Frame.tell( { event: "changed" , isFromOthers: true , docs } );
	},

	// What a page asks for.

	list( page ) {
		return this.ofApp( page ).map( ( { once , at , kind , state , act: { label } , changes , name } ) => ( { id: once , at , state , ...label && { label } , ...kind === "start" ? { lambda: name } : { docs: changes.map( ( { collection , id } ) => ( { collection , id } ) ) } } ) );
	},

	// Keeping.

	// lockOf gives the key that an entry is sealed with. It follows from a key of the account.
	async lockOf( { account , key , number } ) {
		const keys = await Keys.of( account );
		const own = keys.all.get( number ?? keys.newest );
		if ( !own ) throw Keys.closed();
		return { number: number ?? keys.newest , lock: await Crypt.lockOf( Crypt.subkey( Keys.forCollection( own , key ) , "collection.waiting" ) ) };
	},

	// write writes an entry down, and gives whether that worked.
	async write( entry ) {
		return this.writeAll( [ entry ] );
	},

	// rowOf seals an entry. Next to it is only what is needed to find it, and to leave it alone while
	// it is sent.
	async rowOf( entry ) {
		const { size: _ , isLoose: __ , isKept: ___ , ...rest } = entry;
		const { number , lock } = await this.lockOf( { ...entry , number: undefined } );
		const bytes = Crypt.utf8( JSON.stringify( rest ) );
		entry.size = bytes.length;
		return { once: entry.once , account: entry.account , key: entry.key , number , isSent: entry.state === "waiting" && entry.wasSent , sealed: await Crypt.sealHere( lock , entry.once , bytes ) };
	},

	// writeAll writes some down, and takes others out in the same step. What cannot be written is in
	// this tab only, which `isLoose` says.
	async writeAll( entries , gone = [] ) {
		if ( entries.length === 0 ) return true;
		for ( const entry of entries ) entry.turn = ( entry.turn ?? 0 ) + 1;
		try {
			const rows = await Promise.all( entries.map( ( entry ) => this.rowOf( entry ) ) );
			await this.change( ( store ) => {
				for ( const [ at , row ] of rows.entries() ) {
					if ( !entries[ at ].isKept ) {
						store.put( row , row.once );
						continue;
					}
					// Another tab can have taken it out, as when somebody signs out.
					const asked = store.getKey( row.once );
					asked.onsuccess = () => { if ( asked.result !== undefined ) store.put( row , row.once ); };
				}
				for ( const once of gone ) store.delete( once );
			});
			for ( const entry of entries ) Object.assign( entry , { isLoose: false , isKept: true } );
			return true;
		} catch ( error ) {
			console.warn( "This change is not kept in the browser:" , error );
			for ( const entry of entries ) entry.isLoose = true;
			return false;
		}
	},

	// ifThere does something with entries in one step, if all of them are still written down, and
	// gives whether they are. With `isFree`, none may be on its way to the host.
	async ifThere( entries , isFree , work ) {
		let isRight = true;
		try {
			await this.change( ( store ) => {
				let left = entries.length;
				for ( const { once , isLoose } of entries ) {
					const asked = store.get( once );
					asked.onsuccess = () => {
						if ( asked.result ? isFree && asked.result.isSent : !isLoose ) isRight = false;
						if ( --left === 0 && isRight ) work( store );
					};
				}
			});
		} catch ( error ) {
			// What was never written down is only in this tab. Anything else would come back.
			if ( isFree && entries.some( ( { isLoose } ) => !isLoose ) ) throw Docs.failure( 500 , "not_left_out" , "The browser could not take it out." );
			console.warn( error );
		}
		return isRight;
	},

	// take takes entries out, unless one of them is on its way.
	async take( entries ) {
		const isFree = ( { once , state , wasSent } ) => this.entries.has( once ) && !( state === "waiting" && wasSent );
		if ( !entries.every( isFree ) ) return false;
		const isTaken = await this.ifThere( entries , true , ( store ) => { for ( const { once } of entries ) store.delete( once ); } );
		// This tab can have begun to send one just now.
		if ( !isTaken ) return false;
		for ( const entry of entries ) {
			this.entries.delete( entry.once );
			entry.isKept = false;
		}
		return true;
	},

	// claim writes down that entries are sent now, with what is left to ask once they are saved. It
	// gives false if somebody left one out meanwhile.
	async claim( batches ) {
		if ( batches.length === 0 ) return true;
		const entries = batches.map( ( { entry } ) => entry );
		const old = entries.map( ( { wasSent , sentAt } ) => ( { wasSent , sentAt } ) );
		for ( const { entry , questions = [] } of batches ) Object.assign( this.sent( entry ) , { asked: questions , turn: ( entry.turn ?? 0 ) + 1 } );
		let rows = [];
		try { rows = await Promise.all( entries.map( ( entry ) => this.rowOf( entry ) ) ); } catch ( error ) { console.warn( error ); }
		const isThere = await this.ifThere( entries , false , ( store ) => { for ( const row of rows ) store.put( row , row.once ); } );
		const isRight = isThere && entries.every( ( entry ) => this.entries.get( entry.once ) === entry );
		if ( !isRight ) for ( const [ at , entry ] of entries.entries() ) Object.assign( entry , old[ at ] );
		return isRight;
	},

	async remove( entry ) {
		this.entries.delete( entry.once );
		await this.erase( entry.once );
	},

	async erase( once ) {
		await this.change( ( store ) => store.delete( once ) ).catch( ( error ) => console.warn( error ) );
	},

	// load reads what is written down, also by other tabs. What somebody else left stays closed,
	// and it gives how many those are. With `takesSending` it takes what a tab is sending too.
	async load( takesSending = false ) {
		let found;
		const before = new Set( this.entries.keys() );
		try { await this.change( ( store ) => { found = store.getAll(); } ); } catch ( error ) {
			// What is in this tab is still sent.
			console.warn( error );
			return 0;
		}
		const alive = new Set( ( await navigator.locks.query() ).held.map( ( { name } ) => name ) );
		const entries = new Map();
		const there = new Set();
		let closed = 0;
		for ( const row of found.result ) {
			there.add( row.once );
			let entry;
			try {
				const { lock } = await this.lockOf( row );
				entry = Fields.read( new TextDecoder().decode( await Crypt.openHere( lock , row.once , row.sealed ) ) );
			} catch ( error ) {
				console.debug( error );
				closed++;
				continue;
			}
			Object.assign( entry , { size: row.sealed.length , isKept: true } );
			// The tab that was sending it is gone, and nobody knows how far it came.
			if ( entry.state === "sending" ) {
				if ( !takesSending && ( entry.tab === this.tab || alive.has( `${this.NAME} ${entry.tab}` ) ) ) continue;
				Object.assign( entry , { state: "waiting" , wasSent: true , sentAt: Date.parse( entry.at ) } );
			}
			this.last = Math.max( this.last , entry.order );
			entries.set( row.once , entry );
		}
		// This tab can have gone on meanwhile, and what it did is newer than what was read. One whose
		// row is gone was taken out by another tab, unless it was never written.
		const now = new Map();
		for ( const [ once , known ] of this.entries ) {
			const entry = entries.get( once );
			if ( entry ) now.set( once , entry.turn > known.turn ? Object.assign( known , entry ) : known );
			else if ( there.has( once ) || known.isLoose || !before.has( once ) ) now.set( once , known );
		}
		for ( const [ once , entry ] of entries ) if ( !this.entries.has( once ) && !before.has( once ) ) now.set( once , entry );
		this.entries = now;
		return closed;
	},

	// isAtRisk says whether something is in this tab only, and goes when it closes.
	isAtRisk() {
		return [ ...this.entries.values() ].some( ( { isLoose } ) => isLoose );
	},

	// count says how many changes wait in this browser, for whomever.
	async count() {
		let count = [ ...this.entries.values() ].filter( ( { isLoose } ) => isLoose ).length;
		let asked;
		await this.change( ( store ) => { asked = store.count(); } );
		count += asked.result;
		return count;
	},

	// canLeave asks before changes go that nobody else has, when somebody signs out.
	async canLeave() {
		let count;
		try { count = await this.count(); } catch ( error ) {
			console.warn( error );
			count = this.entries.size;
		}
		return count === 0 || Ask.show( Text.get( "waiting.leave_heading" ) , Text.get( "waiting.leave" , { count } ) , Text.get( "waiting.leave_yes" ) , Text.get( "ask.not_now" ) );
	},

	// untilSaved waits until the host has a doc, for something that belongs to it.
	async untilSaved( page , of , id , signal ) {
		const isIt = ( { account , changes } ) => account === page.me.id && changes.some( ( one ) => one.of === of && one.id === id );
		while ( Page.isOpen( page ) && !signal?.aborted ) {
			await Away.until( signal );
			if ( ![ ...this.entries.values() ].some( ( entry ) => entry.state === "waiting" && isIt( entry ) ) ) return;
			if ( !Away.isAway && !this.due().some( isIt ) ) throw Docs.failure( 409 , "cannot_wait" , "An earlier change of this doc needs an answer first." );
			if ( !this.sending ) this.sendSoon();
			await this.rest( this.LOOK );
		}
	},

	// forget leaves nothing. The person was asked.
	async forget() {
		this.entries.clear();
		await this.change( ( store ) => store.clear() ).catch( ( error ) => console.warn( error ) );
		this.channel?.postMessage( {} );
	},

	async change( work ) {
		const database = await new Promise( ( resolve , reject ) => {
			const opening = indexedDB.open( this.NAME );
			opening.onupgradeneeded = () => opening.result.createObjectStore( "changes" );
			opening.onsuccess = () => resolve( opening.result );
			opening.onerror = () => reject( opening.error );
		});
		try {
			await new Promise( ( resolve , reject ) => {
				const change = database.transaction( "changes" , "readwrite" , { durability: "relaxed" } );
				change.oncomplete = resolve;
				change.onabort = () => reject( change.error );
				work( change.objectStore( "changes" ) );
			});
		} finally {
			database.close();
		}
	},
};
