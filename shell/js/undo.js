// Undo and redo of what was done in an app. The host keeps what everyone did, and takes back
// what it can read. For the rest it gives its notes, and what a doc would be is worked out,
// sealed and signed here.
const Undo = {
	// For how long it begins again because someone else was faster, in milliseconds.
	TRY_FOR: 20_000,
	WAIT: 50,
	// How often it sends a request again whose answer got lost, and how long it waits.
	TRIES: 4,
	LOST_WAIT: 700,
	// What goes in one batch at most.
	MOST: 500,
	MOST_CHARACTERS: 4_000_000,
	// How many docs a question names.
	NAMES: 3,

	// One after the other, also if someone presses quickly.
	turn: Promise.resolve(),

	start() {
		for ( const direction of [ "undo" , "redo" ] ) document.getElementById( `bar-${direction}` ).addEventListener( "click" , () => this.press( direction ) );
	},

	// press takes back what was done last, or does it again, and says so. It gives whether
	// anything was.
	press( direction ) {
		const work = async () => {
			try {
				return await this.go( direction );
			} catch ( error ) {
				this.say( Screen.sayingOf( error ) );
				return false;
			}
		};
		const done = this.turn.then( work );
		this.turn = done;
		return done;
	},

	say( text , button ) {
		const said = document.getElementById( "manage-said" );
		if ( text ) said.show( text , button ); else said.close();
	},

	other: ( direction ) => direction === "undo" ? "redo" : "undo",

	async go( direction ) {
		// The page may still be saving what is to be undone. An upload takes as long as it takes.
		await Docs.settle( () => Files.uploads );
		let skip = false;
		let hasMoved = false;
		for ( const end = Date.now() + this.TRY_FOR; ; ) {
			const page = Page.current;
			if ( !page ) return this.takeSetting( direction );
			if ( page.isLeaving ) return false;
			if ( page.past ) {
				this.say( Text.get( "history.in_the_past" ) );
				return false;
			}
			const here = await this.goHere( page , direction );
			if ( here !== null ) return here;
			const next = await this.next( page , direction );
			if ( page !== Page.current ) return false;
			const step = this.stepBefore( page , next , direction );
			if ( step ) return this.doStep( page , step , direction );
			if ( !next ) {
				this.say( Text.get( `undo.nothing_to_${direction}` ) );
				return false;
			}
			// What belongs to another page of the app may be in collections that this one does not
			// list.
			if ( next.view && !hasMoved && Page.viewAt( page , this.pathOf( page , next ) ) === null ) {
				hasMoved = true;
				await Shell.visit( this.pathOf( page , next ) );
				continue;
			}
			try {
				const done = await this.take( page , next , direction , skip );
				this.count( page , next , direction , done.isFinal );
				this.show( page , next , done );
				this.tellDone( next , done , direction );
				return true;
			} catch ( error ) {
				if ( error.code !== "changed" || Date.now() > end ) throw error;
				const { clashes , key_number } = error.details;
				if ( clashes ) {
					if ( !await this.askAbout( page , clashes , direction ) ) return false;
					skip = true;
				} else {
					if ( key_number ) await Keys.of( page.me.id , true );
					await this.wait( this.WAIT );
				}
			}
		}
	},

	// goHere takes back what waits in this browser, or what was saved while the host is away now. It
	// gives null if that is up to the host.
	async goHere( page , direction ) {
		const [ from , to ] = this.lists( page , direction );
		const last = from.at( -1 );
		const say = ( label , name ) => {
			const what = label ?? name;
			this.sayDone( Text.get( `undo.${direction === "undo" ? "undone" : "redone"}${what ? "_what" : ""}` , { what } ) , direction );
			return true;
		};
		if ( direction === "undo" ) {
			const waits = await this.waitsFor( page );
			if ( waits && !( last?.step !== undefined && last.at > Date.parse( waits.at ) ) ) {
				if ( waits.view ) Page.moveOn( page , this.pathOf( page , waits ) );
				if ( !await Waiting.undo( waits.entries ) ) throw this.needsHost();
				// The host can have a part of it already, which is next then.
				const isPart = page.saved?.has( waits.action );
				this.move( page , ( { action } ) => action === waits.action && !isPart , waits , direction );
				return say( waits.label , waits.name );
			}
		} else if ( last?.entries ) {
			await Waiting.redo( page , last.entries );
			from.pop();
			if ( !to.some( ( { action } ) => action === last.action ) ) to.push( { action: last.action } );
			return say( last.label , last.name );
		}
		if ( !Away.isAway ) return null;
		if ( last?.step !== undefined ) return this.doStep( page , last , direction );
		if ( direction === "redo" && last?.back ) {
			const back = Waiting.waitingOf( last.back );
			if ( !back || !await Waiting.undo( back ) ) throw this.needsHost();
			from.pop();
			to.push( { action: last.action } );
			return say( last.label , last.name );
		}
		const saved = direction === "undo" && last && page.saved?.get( last.action );
		const changes = saved && await Waiting.backOf( page , saved );
		if ( !changes ) throw this.needsHost();
		// It is a change like any other, and waits.
		const act = Page.actOf( page , { label: saved[ 0 ].act.label } );
		const envelope = await Docs.answer( page , { verb: "docs.batch" , input: { changes } , ...act } );
		if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
		await Waiting.markBack( act.action_id );
		const about = { label: saved[ 0 ].act.label , name: saved.at( -1 ).changes.at( -1 ).name };
		from.pop();
		to.push( { action: last.action , back: act.action_id , ...about } );
		for ( const entry of saved ) Waiting.tellPage( page , Waiting.touchedBy( entry ) );
		return say( about.label , about.name );
	},

	// waitsFor gives what waits and is next, or null. What is on its way to the host is saved first,
	// so that nothing before it is taken back in its place.
	async waitsFor( page ) {
		let waits = Waiting.lastOf( page );
		// The host does not know yet what was taken back without it.
		if ( ( waits?.isSent || Waiting.hasBack( page ) ) && !Away.isAway ) {
			await Promise.race( [ Waiting.send().catch( () => {} ) , Waiting.rest( Waiting.PATIENCE ) ] );
			waits = Waiting.lastOf( page );
		}
		if ( waits?.isSent || !waits && !Away.isAway && Waiting.hasBack( page ) ) throw this.needsHost();
		return waits;
	},

	needsHost() {
		return new HostError( 0 , { code: "needs_host" , message: Text.get( "waiting.needs_host" ) , source: "browser" } );
	},

	// takeSetting is for the screens of the host, where only the owner changes something.
	async takeSetting( direction ) {
		if ( Shell.main || !await Manage.canLeave() ) return false;
		let done;
		try {
			done = await Transport.send( "settings.undo" , { direction } );
		} catch ( error ) {
			if ( ![ "nothing_to_undo" , "not_allowed" , "not_signed_in" ].includes( error.code ) ) throw error;
			this.say( Text.get( `undo.nothing_to_${direction}` ) );
			return false;
		}
		// What the screen shows is from before.
		await Shell.open();
		this.tellDone( done , { label: done.name , changed: [] } , direction );
		return true;
	},

	pathOf( page , { view } ) {
		return ( page.base + view ).replace( /\/$/ , "" ) || "/";
	},

	wait( time ) {
		return new Promise( ( resolve ) => { setTimeout( resolve , time ); } );
	},

	// ask sends the same request again if its answer got lost, and the host does it only once.
	async ask( page , verb , input , act ) {
		const idempotency_key = Transport.newId();
		for ( let left = this.TRIES; ; left-- ) {
			const envelope = await Updating.insist( page , () => Page.send( page , { verb , input , idempotency_key , ...act } ) );
			if ( !envelope.error ) return envelope.result;
			const { source , code } = envelope.error;
			const isLost = source === "browser" && code === "unreachable" || source === "host" && [ 429 , 503 ].includes( envelope.status );
			if ( !isLost || left === 0 ) throw new HostError( envelope.status , envelope.error );
			await this.wait( Math.max( ( envelope.error.retry_after ?? 0 ) * 1000 , this.LOST_WAIT ) );
		}
	},

	async next( page , direction ) {
		try {
			return await this.ask( page , "actions.next" , { direction } );
		} catch ( error ) {
			if ( error.code !== "nothing_to_undo" ) throw error;
			return null;
		}
	},

	async askAbout( page , clashes , direction ) {
		const names = [ ...new Set( clashes.map( ( { name } ) => name || Text.get( "undo.something" ) ) ) ];
		const shown = names.slice( 0 , this.NAMES ).map( ( name ) => `“${name}”` ).join( ", " );
		const more = names.length - this.NAMES;
		const text = Text.get( `undo.clash_${direction}` , { names: more > 0 ? Text.get( "undo.and_more" , { name: shown , count: more } ) : shown } );
		return await Ask.show( Text.get( "ask.from_app" , { app: page.app.name } ) , text , Text.get( `undo.rest_${direction}` ) , Text.get( "ask.not_now" ) ) && page === Page.current;
	},

	// Taking back.

	// take gives { changed , names , label }.
	async take( page , next , direction , skip ) {
		const done = { changed: [] , names: next.names , label: next.label };
		// All batches of one undo are one action.
		const act = { action_id: Transport.newId() , view: Page.addressOf( page ) };
		for ( ;; ) {
			const answer = await this.ask( page , `actions.${direction}` , { action: next.action , skip_clashes: skip } , act );
			if ( answer.docs ) return this.takeSealed( page , answer , direction , skip , act , done );
			done.changed.push( ...answer.changed );
			if ( !answer.more ) return done;
		}
	},

	// takeSealed does it for docs that the host cannot open. Nothing is saved before all of it
	// is worked out.
	async takeSealed( page , answer , direction , skip , act , done ) {
		const { action , standing } = answer;
		const [ docs , shares , permits ] = [ [ ...answer.docs ] , [ ...answer.shares ?? [] ] , { ...answer.permits } ];
		for ( let { before } = answer; before; ) {
			const part = await this.ask( page , `actions.${direction}` , { action , before } );
			if ( part.standing !== standing || !part.docs ) throw this.changed();
			docs.push( ...part.docs );
			shares.push( ...part.shares ?? [] );
			Object.assign( permits , part.permits );
			if ( part.before && part.before >= before ) throw this.changed();
			( { before } = part );
		}
		const sealed = docs.filter( ( { notes } ) => notes );
		await Promise.all( [ ...new Set( sealed.map( ( { collection } ) => collection ) ) ].map( ( collection ) => Docs.sync( page , Docs.collection( page , { collection } , true ) ) ) );
		const checked = new Map();
		const made = await Promise.all( sealed.map( ( one ) => this.work( page , one , permits , checked ) ) );
		const clashes = made.flatMap( ( one ) => one.clashes );
		if ( clashes.length > 0 && !skip ) throw this.changed( { clashes } );
		done.label ??= made.find( ( { label } ) => label )?.label;
		done.names = [ ...made.map( ( { name } ) => name ) , ...done.names ?? [] ].filter( Boolean );
		done.count = docs.length;

		// What lambdas did elsewhere cannot be put back if something else fails, so they are asked
		// only now.
		if ( answer.has_calls ) await this.ask( page , `actions.${direction}` , { action , calls: true } , act );
		// The host looks for clashes of its own, so those docs go first.
		const own = docs.filter( ( { notes } ) => !notes ).map( ( { collection , uuid } ) => ( { entry: { verb: "docs.undo" , input: { collection , uuid } } } ) );
		// Who has something changes last, as nobody has to lose what is gone after this.
		const given = shares.map( ( { uuid , share } ) => ( { seal: async () => done.changed.push( ...[ await Sharing.takeBack( page , share , act ) ].filter( Boolean ) ) , entry: { verb: "docs.undo" , input: { uuid , leave: true } } } ) );
		const left = [ ...own , ...made ];
		if ( left.length === 0 ) left.push( ...given.splice( 0 ) );
		while ( left.length > 0 ) {
			const batch = await this.batchOf( left , act );
			if ( left.length === 0 ) left.push( ...given.splice( 0 ) );
			const undoes = { action , standing , direction };
			const { results , changed , more , is_final } = await this.ask( page , "docs.batch" , { changes: batch.map( ( { entry } ) => entry ) , undoes , skip_clashes: skip } , act );
			done.changed.push( ...changed );
			for ( const [ at , { item , copy , collection } ] of batch.entries() ) {
				if ( !item ) continue;
				copy.learn( item , results[ at ] );
				done.changed.push( { collection: collection.name , id: item.id , uuid: item.uuid , revision: item.revision , deleted: item.deleted } );
			}
			// More of it came in since the notes were given.
			if ( more && left.length === 0 ) throw this.changed();
			done.isFinal = is_final === true;
		}
		// With the doc gone, that says more.
		if ( shares.length > 0 && !done.changed.some( ( { deleted } ) => deleted ) ) done.label ??= await Past.sharesOf( page , shares.map( ( { share } ) => share ) );
		return done;
	},

	// batchOf takes as many as go into one batch.
	async batchOf( left , act ) {
		const batch = [];
		for ( let characters = 0; left.length > 0 && batch.length < this.MOST && characters < this.MOST_CHARACTERS; ) {
			const one = left.shift();
			// Each is sealed only now, as all of them at once can take much memory.
			if ( one.seal ) await one.seal( act );
			characters += one.entry.input.body?.length ?? 0;
			batch.push( one );
		}
		return batch;
	},

	changed( details = {} ) {
		return Docs.failure( 412 , "changed" , "This changed at the same moment. Try again." , details );
	},

	// work says what a doc is without the changes that its notes are about. With `isWhole` those
	// are of many actions, and what is noted now is only the difference.
	async work( page , one , permits , checked , isWhole = false ) {
		const collection = Docs.collection( page , one , true );
		const copy = Docs.copy( page , collection );
		const known = copy.docs.get( one.uuid );
		if ( !known?.item.sealed || !isWhole && one.notes.length !== one.parts ) throw copy.bad( known?.item.id ?? one.uuid );
		const { item } = known;
		const isThere = !item.deleted && !item.expired;
		// Someone deleted it or brought it back since the notes were given.
		if ( isThere === Boolean( one.was ) ) throw this.changed();
		const permitOf = ( id ) => {
			const place = `${collection.id}/${id}`;
			if ( !checked.has( place ) ) checked.set( place , copy.readPermit( id , permits[ id ] ) );
			return checked.get( place );
		};
		const notes = await copy.openNotes( item , one.notes , permitOf );
		const data = isThere ? copy.dataOf( known ) : await copy.openOld( one.was , permits );
		const back = Back.take( notes.flatMap( ( { changes } ) => [ ...changes ].reverse() ) , isThere , data );
		const name = Fields.nameOf( back.isThere ? back.data : data , collection.name_field );
		const shown = Fields.nameOf( data , collection.name_field );
		const clashes = back.clashes.map( ( { path , value } ) => ( { collection: collection.name , id: item.id , name: shown , field: path , value } ) );
		const made = { collection , copy , name: notes[ 0 ].name , clashes , label: notes.find( ( { label } ) => label )?.label };

		// The time that it had before, if nobody chose another since.
		const now = item.delete_at ?? null;
		const { before } = one.notes.at( -1 ).delete_at;
		const isOwn = back.isThere && ( one.notes[ 0 ].delete_at.after ?? null ) === now;
		const time = isOwn ? before && Date.parse( before ) > Date.now() ? before : null : now;
		const changes = isWhole && back.isThere ? [ ...isThere ? [] : [ { kind: "restored" } ] , ...Back.changesOf( "docs.replace" , {} , data , back.data ) ] : back.changes;
		if ( isWhole && changes.length === 0 && ( !back.isThere || time === now ) ) return made;
		made.isDeleted = !back.isThere;
		if ( changes.length === 0 && ( !back.isThere || time === now ) ) return { ...made , entry: { verb: "docs.undo" , input: { collection: collection.name , uuid: one.uuid , leave: true } } };
		made.seal = async ( act ) => {
			const { item: next , note } = await copy.seal( item , item.id , back.data , !back.isThere , act , { name , changes } );
			made.item = { ...next , ...time && !next.deleted && { delete_at: time } };
			made.entry = Docs.entryOf( collection , next , { ...note , ...!isWhole && { parts: one.parts } , ...!isThere && back.isThere && { restore: true } , ...time !== now && { delete_at: time } } );
		};
		return made;
	},

	// Showing it.

	// show leads to where it was done. A page that wants to know what changed is told, and any
	// other is loaded again, at the place where it was.
	show( page , next , { changed } ) {
		if ( page !== Page.current ) return;
		if ( next.view ) Page.moveOn( page , this.pathOf( page , next ) );
		if ( page.hears ) Frame.tell( { event: "changed" , docs: changed.map( ( { collection , id , file , deleted } ) => ( { collection , id , ...file && { file } , deleted: deleted === true } ) ) } );
		else Frame.again( ( place ) => { page.place = place; } );
	},

	tellDone( next , { label , names = [] , count = 0 , changed , isFinal = false } , direction ) {
		const [ name ] = names;
		const more = Math.max( count , new Set( changed.map( ( { uuid } ) => uuid ) ).size ) - 1;
		const what = label ?? ( name && more > 0 ? Text.get( "undo.and_more" , { name , count: more } ) : name );
		const kind = `${direction === "undo" ? "undone" : "redone"}${what ? "_what" : ""}`;
		const text = Text.get( `undo.${kind}` , { what } );
		const from = next.is_here ? "" : ` ${Text.get( "undo.elsewhere" , { browser: next.browser } )}`;
		this.sayDone( text + from , direction , isFinal );
	},

	// sayDone offers the way back, unless there is none: nothing is shared again by a redo.
	sayDone( text , direction , isFinal = false ) {
		const other = this.other( direction );
		if ( isFinal ) return this.say( text );
		this.say( text , { button: Text.get( `undo.${other}` ) , run: () => this.press( other ) } );
	},

	// Steps on the screen only. A page has its functions for them, and here is only in which
	// order they came. In `done` and `undone` the last one is next.

	begin( page ) {
		Object.assign( page , { done: [] , undone: [] , hears: false } );
	},

	// forget is for a page that loaded again. Its functions are gone.
	forget( page ) {
		for ( const name of [ "done" , "undone" ] ) page[ name ] = page[ name ].filter( ( { step } ) => step === undefined );
		page.hears = false;
	},

	// isStep says whether a verb that worked can have changed something that can be taken back.
	isStep( verb , input ) {
		if ( verb.startsWith( "docs." ) ) return !Docs.READS.has( verb ) && verb !== "docs.purge";
		if ( verb.startsWith( "files." ) ) return [ "files.put" , "files.rename" , "files.restore" ].includes( verb ) || verb === "files.delete" && input?.for_good !== true;
		return Docs.CALLS.has( verb );
	},

	// add puts a step of the page after everything that was done.
	add( page , { step , label } ) {
		if ( typeof step !== "string" || step.length > 60 ) throw Fields.wrong( "step" , "step must be a short text." );
		const known = Dialogs.text( { label } , "label" , "" , 200 );
		page.done.push( { step , label: known , at: Date.now() } );
		page.undone = [];
	},

	// note remembers that something was saved here.
	note( page , action ) {
		page.undone = [];
		// What it offers is about something before that, and it would hide what the page says.
		this.say( "" );
		if ( !page.done.some( ( one ) => one.action === action ) ) page.done.push( { action } );
	},

	// lists gives where the next one is taken from, and where it goes.
	lists: ( page , direction ) => direction === "undo" ? [ page.done , page.undone ] : [ page.undone , page.done ],

	// stepBefore gives the next step on the screen, if that comes before what the host has next.
	stepBefore( page , next , direction ) {
		const [ from ] = this.lists( page , direction );
		const at = from.findLastIndex( ( { step } ) => step !== undefined );
		if ( at === -1 ) return null;
		const known = next ? from.findLastIndex( ( { action } ) => action === next.action ) : -1;
		// What another device did is in no list here.
		const isFirst = !next || ( known === -1 ? direction === "redo" || from[ at ].at > Date.parse( next.at ) : at > known );
		return isFirst ? from[ at ] : null;
	},

	doStep( page , step , direction ) {
		this.move( page , ( one ) => one === step , step , direction );
		Frame.tell( { event: "step" , id: step.step , direction } );
		const what = step.label;
		this.sayDone( Text.get( `undo.${direction === "undo" ? "undone" : "redone"}${what ? "_what" : ""}` , { what } ) , direction );
		return true;
	},

	count( page , { action } , direction , isFinal ) {
		this.move( page , ( one ) => one.action === action , isFinal ? null : { action } , direction );
	},

	move( page , isIt , entry , direction ) {
		const [ from , to ] = this.lists( page , direction );
		const at = from.findLastIndex( isIt );
		if ( at !== -1 ) from.splice( at , 1 );
		if ( entry ) to.push( entry );
	},
};
