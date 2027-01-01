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

	// What was done in this tab, for each account and app, as { name , order , ids , isSure }, the last one last. The
	// notes that the host gives are signed with one of the `ids`. It holds nothing else, and the
	// tab has it also after it loaded again.
	KEY: "lambda-acts",
	KEPT: 200,

	// The newest number that says in which order things were done here.
	last: 0,
	// One after the other, also if someone presses quickly.
	turn: Promise.resolve(),
	waits: 0,
	// Where the one that is on its turn was asked for.
	at: null,

	start() {
		for ( const direction of [ "undo" , "redo" ] ) document.getElementById( `bar-${direction}` ).addEventListener( "click" , () => this.press( direction ) );
	},

	// press takes back what was done last, or does it again, and says so. It gives whether
	// anything was. It counts only where it was asked for: its turn can come when the person is in
	// another app, or on a screen of the host, whose own changes no page may take back.
	press( direction , where = this.where() ) {
		if ( !where || this.waits >= Page.mostWaiting ) return Promise.resolve( false );
		this.waits++;
		const work = async () => {
			this.at = where;
			try {
				return await this.go( direction , where );
			} catch ( error ) {
				if ( where === this.where() ) this.say( Screen.sayingOf( error ) ); else console.warn( error );
				return false;
			} finally {
				this.at = null;
				this.waits--;
			}
		};
		const done = this.turn.then( work );
		this.turn = done;
		return done;
	},

	// where gives the account and the app of a page, or that it is a screen of the host. While a page
	// is loading it is where the undo is that led there, and otherwise nowhere.
	where( page = Page.current ) {
		if ( page ) return `${page.instance?.id} ${page.me?.id} ${page.app?.id}`;
		const path = Visits.path();
		return !Shell.main && ( path === "/" || path.startsWith( "/_host/" ) ) ? "host" : this.at;
	},

	say( text , button ) {
		const said = document.getElementById( "manage-said" );
		if ( text ) said.show( text , button ); else said.close();
	},

	other: ( direction ) => direction === "undo" ? "redo" : "undo",

	async go( direction , where ) {
		// A page that hears nothing of it loads again after that. What is typed there is saved first,
		// and so it is what goes back.
		if ( Page.current && !Page.current.hears && !await Shell.mayLose() ) return false;
		// The page may still be saving what is to be undone. An upload takes as long as it takes.
		await Docs.settle( () => Files.uploads );
		let skip = false;
		let isLeft = null;
		let hasMoved = false;
		for ( const end = Date.now() + this.TRY_FOR; ; ) {
			const page = Page.current;
			if ( where !== this.where() ) return false;
			if ( !page ) return where === "host" && this.takeSetting( direction , where );
			if ( page.isLeaving ) return false;
			if ( page.past ) {
				this.say( Text.get( "history.in_the_past" ) );
				return false;
			}
			if ( direction === "undo" && page.gaveAway?.delete( page.done.at( -1 )?.action ) ) {
				// Another press goes on with what was before that.
				page.done.pop();
				this.say( Text.get( "undo.given" ) );
				return false;
			}
			const here = await this.goHere( page , direction );
			if ( here !== null ) return here;
			const next = await this.nextOf( page , direction );
			if ( page !== Page.current ) return false;
			const on = next?.on ?? page;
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
				const last = direction === "undo" ? this.lastOf( on ) : null;
				const shares = direction === "undo" ? this.sharesOf( on , next.action ) : [];
				const done = await this.take( on , next , direction , skip );
				if ( !done ) return false;
				this.count( page , next , direction , done.isFinal );
				this.show( page , next , done );
				if ( isLeft && shares.length === 0 ) this.say( Text.get( "undo.left" , { names: isLeft } ) );
				else await this.tellShares( on , next , done , direction , shares , last );
				return true;
			} catch ( error ) {
				if ( error.code !== "changed" || Date.now() > end ) throw error;
				const { clashes , key_number , is_all } = error.details;
				if ( clashes && is_all ) {
					// There is no rest to ask about. It counts as undone, so that the next one is what was before it.
					isLeft = this.namesOf( clashes.map( ( { name } ) => name || Text.get( "undo.something" ) ) );
					skip = true;
				} else if ( clashes ) {
					if ( !await this.askAbout( page , clashes , direction ) ) return false;
					skip = true;
				} else {
					if ( key_number ) await Keys.of( on.me.id , true );
					await this.wait( this.WAIT );
				}
			}
		}
	},

	// tellShares says what was done, and who still has what was shared. The host can take back something
	// else than what was done last here, or nothing at all, and say that it did.
	async tellShares( page , next , done , direction , shares , last ) {
		const isOther = shares.length === 0 && last !== null && last.name !== next.action;
		const about = isOther ? last.shares ?? [] : shares;
		let still = { names: [] , isUnsure: false };
		if ( about.length > 0 ) {
			try { still = await Sharing.stillHave( page , about ); } catch ( error ) {
				console.error( error );
				still.isUnsure = true;
			}
		}
		const names = Sharing.join( still.names );
		if ( isOther ) return this.tellDone( next , done , direction , names ? Text.get( "undo.last_shared" , { names } ) : still.isUnsure ? Text.get( "undo.last_unsure" ) : "" );
		if ( names ) return this.say( Text.get( "undo.still_shared" , { names } ) );
		if ( still.isUnsure ) return this.say( Text.get( "undo.unsure_shared" ) );
		this.tellDone( next , done , direction );
	},

	// goHere takes back what waits in this browser, or what was saved while the host is away now. It
	// gives null if that is up to the host.
	async goHere( page , direction ) {
		const [ from , to ] = this.lists( page , direction );
		const last = from.at( -1 );
		const say = ( label , name ) => {
			const what = label ?? name;
			this.sayDone( Text.get( `undo.${direction === "undo" ? "undone" : "redone"}${what ? "_what" : ""}` , { what } ) , direction );
			if ( !page.hears ) Page.again( page );
			return true;
		};
		if ( direction === "undo" ) {
			const waits = await this.waitsFor( page );
			if ( waits && !( last?.step !== undefined && last.at > Date.parse( waits.at ) ) ) {
				if ( waits.view ) Page.moveOn( page , this.pathOf( page , waits ) );
				if ( !await Waiting.undo( waits.entries ) ) throw this.needsHost();
				// The host can have a part of it already, which is next then.
				const isPart = waits.on.saved?.has( waits.action );
				this.move( page , ( { action } ) => action === waits.action && !isPart , waits , direction );
				if ( !isPart ) this.carry( waits.on , waits.action , [] , direction );
				return say( waits.label , waits.name );
			}
		} else if ( last?.entries ) {
			await Waiting.redo( last.on ?? page , last.entries );
			from.pop();
			if ( !to.some( ( { action } ) => action === last.action ) ) to.push( { action: last.action } );
			this.carry( last.on ?? page , last.action , [] , direction );
			return say( last.label , last.name );
		}
		if ( !Away.isAway ) return null;
		if ( last?.step !== undefined ) return this.doStep( page , last , direction );
		if ( direction === "redo" && last?.back ) {
			const back = Waiting.waitingOf( last.back );
			if ( !back || !await Waiting.undo( back ) ) throw this.needsHost();
			from.pop();
			to.push( { action: last.action } );
			this.carry( last.on ?? page , last.action , [] , direction );
			return say( last.label , last.name );
		}
		const on = Sides.all( page ).find( ( { saved } ) => last && saved?.has( last.action ) ) ?? page;
		const saved = direction === "undo" && last && on.saved?.get( last.action );
		const changes = saved && await Waiting.backOf( on , saved );
		if ( !changes ) throw this.needsHost();
		// It is a change like any other, and waits.
		const act = Page.actOf( page , { label: saved[ 0 ].act.label } );
		const envelope = await Docs.answer( on , { verb: "docs.batch" , input: { changes } , ...act } );
		if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
		await Waiting.markBack( act.action_id );
		const about = { label: saved[ 0 ].act.label , name: saved.at( -1 ).changes.at( -1 ).name };
		from.pop();
		to.push( { action: last.action , back: act.action_id , on , ...about } );
		this.carry( on , last.action , [ act.action_id ] , direction );
		for ( const entry of saved ) Waiting.tellPage( page , Waiting.touchedBy( entry ) );
		return say( about.label , about.name );
	},

	// waitsFor gives what waits and is next, or null. What is on its way to the host is saved first,
	// so that nothing before it is taken back in its place.
	async waitsFor( page ) {
		const look = () => Sides.all( page ).map( ( on ) => ( { on , waits: Waiting.lastOf( on ) } ) ).filter( ( { waits } ) => waits )
			.map( ( { on , waits } ) => ( { ...waits , on } ) ).sort( ( one , other ) => one.order - other.order ).at( -1 ) ?? null;
		let waits = look();
		// The host does not know yet what was taken back without it.
		if ( ( waits?.isSent || Waiting.hasBack( page ) ) && !Away.isAway ) {
			await Promise.race( [ Waiting.send().catch( () => {} ) , Waiting.rest( Waiting.PATIENCE ) ] );
			waits = look();
		}
		if ( waits?.isSent || !waits && !Away.isAway && Waiting.hasBack( page ) ) throw this.needsHost();
		return waits;
	},

	needsHost() {
		return new HostError( 0 , { code: "needs_host" , message: Text.get( "waiting.needs_host" ) , source: "browser" } );
	},

	// takeSetting is for the screens of the host. That for people has changes of its own.
	async takeSetting( direction , where ) {
		if ( !await Manage.canLeave() || where !== this.where() ) return false;
		let done;
		try {
			done = location.pathname === "/_host/people" ? await Everyone.undo( direction ) : await Transport.send( "settings.undo" , { direction } );
		} catch ( error ) {
			if ( ![ "nothing_to_undo" , "not_allowed" , "not_signed_in" ].includes( error.code ) ) throw error;
			this.say( Text.get( `undo.nothing_to_${direction}` ) );
			return false;
		}
		// What the screen shows is from before.
		await Shell.open();
		if ( done.more ) this.tellDone( { is_here: true } , { label: done.label , changed: [] } , direction , done.more );
		else this.tellDone( done , { label: done.name , changed: [] } , direction );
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
			const isLost = source === "browser" && code === "unreachable" || source === "host" && [ 429 , 503 ].includes( envelope.status ) && !Maintenance.CODES.has( code );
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

	// nextOf gives what is next on any side of a page: the newest to undo, and to redo what was undone
	// last, which is the oldest. What was undone on one side before something new was done on
	// another is not done again after it.
	async nextOf( page , direction ) {
		const all = await Promise.all( Sides.all( page ).map( async ( on ) => {
			if ( direction === "redo" && this.known()[ this.placeOf( on ) ]?.isOver ) return null;
			try {
				const next = await this.next( on , direction );
				return next && { ...next , on };
			} catch ( error ) {
				if ( on === page || !Sides.GONE.has( error.code ) ) throw error;
				return null;
			}
		}));
		// The host gives whole seconds. Within one, this tab knows which came first.
		const orderOf = ( { on , action } ) => {
			const { done = [] , undone = [] } = this.known()[ this.placeOf( on ) ] ?? {};
			return [ ...done , ...undone ].find( ( { name } ) => name === action )?.order ?? 0;
		};
		const found = all.filter( Boolean ).sort( ( one , other ) => Date.parse( one.at ) - Date.parse( other.at ) || orderOf( one ) - orderOf( other ) );
		return found.at( direction === "undo" ? -1 : 0 ) ?? null;
	},

	placeOf: ( page ) => `${page.me?.id} ${page.app?.id}`,

	async askAbout( page , clashes , direction ) {
		const text = Text.get( `undo.clash_${direction}` , { names: this.namesOf( clashes.map( ( { name } ) => name || Text.get( "undo.something" ) ) ) } );
		return await Ask.show( Text.get( "ask.from_app" , { app: page.app.name } ) , text , Text.get( `undo.rest_${direction}` ) , Text.get( "ask.not_now" ) ) && Page.isShown( page );
	},

	// Taking back.

	// take gives { changed , names , label }, or null if the person did not want it.
	async take( page , next , direction , skip ) {
		const done = { changed: [] , names: next.names , label: next.label };
		// All batches of one undo are one action.
		const act = { action_id: Transport.newId() , view: Page.addressOf( page ) };
		for ( ;; ) {
			const answer = await this.ask( page , `actions.${direction}` , { action: next.action , skip_clashes: skip } , act );
			if ( answer.docs ) return this.takeSealed( page , answer , direction , skip , act , done , next );
			done.changed.push( ...answer.changed );
			if ( answer.more ) continue;
			this.carry( page , next.action , [ act.action_id ] , direction );
			return done;
		}
	},

	// takeSealed does it for docs that the host cannot open. Nothing is saved before all of it
	// is worked out.
	async takeSealed( page , answer , direction , skip , act , done , next ) {
		const { action , standing } = answer;
		const [ docs , shares , given ] = [ [ ...answer.docs ] , [ ...answer.shares ?? [] ] , Copy.joinProofs( {} , answer ) ];
		for ( let { before } = answer; before; ) {
			const part = await this.ask( page , `actions.${direction}` , { action , before } );
			if ( part.standing !== standing || !part.docs ) throw this.changed();
			docs.push( ...part.docs );
			shares.push( ...part.shares ?? [] );
			Copy.joinProofs( given , part );
			if ( part.before && part.before >= before ) throw this.changed();
			( { before } = part );
		}
		const sealed = docs.filter( ( { notes } ) => notes );
		// Only what this account did is taken back here. Under a list its signature says whose a note is.
		if ( sealed.some( ( { notes } ) => notes.some( ( { by } ) => ( by ?? page.me.id ) !== page.me.id ) ) ) throw this.notThat();
		await Promise.all( [ ...new Set( sealed.map( ( { collection } ) => collection ) ) ].map( ( collection ) => Docs.sync( page , Docs.collection( page , { collection } , true ) ) ) );
		const checked = new Map();
		const made = await Promise.all( sealed.map( ( one ) => this.work( page , one , given , checked ) ) );
		if ( action !== next.action ) throw this.notThat();
		if ( sealed.length + shares.length > 0 && !await this.mayTake( page , next , direction , sealed , made , shares.map( ( { share } ) => share ) ) ) return null;
		const clashes = made.flatMap( ( one ) => one.clashes );
		// Nothing is left to do if all of it was changed since.
		const is_all = docs.length === sealed.length && shares.length === 0 && !answer.has_calls && made.every( ( { seal } ) => !seal );
		if ( clashes.length > 0 && !skip ) throw this.changed( { clashes , is_all } );
		done.label ??= made.find( ( { label } ) => label )?.label;
		done.names = [ ...made.map( ( { name } ) => name ) , ...done.names ?? [] ].filter( Boolean );
		done.count = docs.length;

		// What lambdas did elsewhere cannot be put back if something else fails, so they are asked
		// only now.
		if ( answer.has_calls ) await this.ask( page , `actions.${direction}` , { action , calls: true } , act );
		// The host looks for clashes of its own, so those docs go first.
		const own = docs.filter( ( { notes } ) => !notes ).map( ( { collection , uuid } ) => ( { entry: { verb: "docs.undo" , input: { collection , uuid } } } ) );
		// Who has something changes last, as nobody has to lose what is gone after this.
		const back = shares.map( ( { uuid , share } ) => ( { seal: async () => done.changed.push( ...[ await Sharing.takeBack( page , share , act ) ].filter( Boolean ) ) , entry: { verb: "docs.undo" , input: { uuid , leave: true } } } ) );
		const left = [ ...own , ...made ];
		if ( left.length === 0 ) left.push( ...back.splice( 0 ) );
		while ( left.length > 0 ) {
			const batch = await this.batchOf( left , act );
			if ( left.length === 0 ) left.push( ...back.splice( 0 ) );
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
		this.carry( page , action , [ act.action_id ] , direction );
		// With the doc gone, that says more.
		if ( shares.length > 0 && !done.changed.some( ( { deleted } ) => deleted ) ) done.label ??= await Past.sharesOf( page , shares.map( ( { share } ) => share ) );
		return done;
	},

	notThat() {
		return Firsts.bad( "The host gave another action than the one that was asked for." );
	},

	// mayTake says whether these notes are from what was done last in this tab. The host could give
	// those of anything else that this account did. So for all others, such as what another device did, the
	// person says yes first. That counts until something else is done here.
	async mayTake( page , next , direction , docs , made , shares ) {
		// Somebody else can have made it only now, so that is asked about each time. Nobody signs when a doc
		// ends, so that is too.
		const isDoubtful = made.some( ( one ) => one.isDoubtful );
		const ending = made.filter( ( { endsAt } ) => endsAt );
		if ( !isDoubtful && ending.length === 0 && ( page.takesOthers || this.isLast( page , next.action , direction , docs.flatMap( ( { notes } ) => notes ) , shares ) ) ) return true;
		const namesOf = ( all ) => this.namesOf( all.map( ( { name } ) => name || Text.get( "undo.something" ) ) );
		const gone = made.filter( ( { isDeleted } ) => isDeleted );
		const ended = await Promise.all( shares.map( ( share ) => Past.sharesOf( page , [ share ] ) ) );
		const names = made.length > 0 ? namesOf( made ) : this.namesOf( ended );
		const lines = [ Text.get( `undo.other_${direction}` , { names } ) , ended.length > 0 && Text.get( "undo.other_shares" , { what: Sharing.join( ended ) } ) , gone.length > 0 && Text.get( "undo.other_deletes" , { names: namesOf( gone ) } ) , ...ending.map( ( { name , endsAt } ) => Text.get( "undo.ends" , { name: name || Text.get( "undo.something" ) , time: Build.time( endsAt ) } ) ) , isDoubtful && Text.get( "undo.other_doubtful" ) ];
		const isYes = await Ask.show( Text.get( "ask.from_app" , { app: page.app.name } ) , lines.filter( Boolean ).join( "\n" ) , Text.get( `undo.${direction}` ) , Text.get( "ask.not_now" ) );
		if ( !isYes || !Page.isShown( page ) ) return false;
		page.takesOthers = true;
		return true;
	},

	namesOf( all ) {
		const names = [ ...new Set( all ) ];
		const shown = names.slice( 0 , this.NAMES ).map( ( name ) => `“${name}”` ).join( ", " );
		return names.length > this.NAMES ? Text.get( "undo.and_more" , { name: shown , count: names.length - this.NAMES } ) : shown;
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
	async work( page , one , given , checked , isWhole = false ) {
		const collection = Docs.collection( page , one , true );
		const copy = Docs.copy( page , collection );
		const known = copy.docs.get( one.uuid );
		if ( !known?.item.sealed || !isWhole && one.notes.length !== one.parts ) throw copy.bad( known?.item.id ?? one.uuid );
		const { item } = known;
		const isThere = !item.deleted && !item.expired;
		// Someone deleted it or brought it back since the notes were given.
		if ( isThere === Boolean( one.was ) ) throw this.changed();
		if ( !checked.has( collection.id ) ) checked.set( collection.id , copy.proofsOf( given ) );
		const proofs = checked.get( collection.id );
		const notes = await copy.openNotes( item , one.notes , proofs );
		const data = isThere ? copy.dataOf( known ) : await copy.openLast( one.uuid , one.was , proofs );
		const back = Back.take( notes.flatMap( ( { changes } ) => [ ...changes ].reverse() ) , isThere , data );
		const name = Fields.nameOf( back.isThere ? back.data : data , collection.name_field );
		const shown = Fields.nameOf( data , collection.name_field );
		const clashes = back.clashes.map( ( { path , value } ) => ( { collection: collection.name , id: item.id , name: shown , field: path , value } ) );
		const isDoubtful = notes.some( ( one ) => one.isDoubtful ) || !isThere && !item.was && await copy.isDoubtful( Copy.givenOf( one.was ) , proofs );
		const made = { collection , copy , uuid: one.uuid , isDoubtful , name: notes[ 0 ].name , clashes , label: notes.find( ( { label } ) => label )?.label };

		// The time that it had before, if nobody chose another since.
		const now = item.delete_at ?? null;
		const { before } = one.notes.at( -1 ).delete_at;
		const isOwn = back.isThere && ( one.notes[ 0 ].delete_at.after ?? null ) === now;
		const time = isOwn ? before && Date.parse( before ) > Date.now() ? before : null : now;
		const changes = isWhole && back.isThere ? [ ...isThere ? [] : [ { kind: "restored" } ] , ...Back.changesOf( "docs.replace" , {} , data , back.data ) ] : back.changes;
		if ( isWhole && changes.length === 0 && ( !back.isThere || time === now ) ) return made;
		Object.assign( made , { isDeleted: !back.isThere , becomes: back.isThere ? Fields.plain( back.data ) : "" , ...back.isThere && time !== now && time && { endsAt: time } } );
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
		if ( !Page.isShown( page ) ) return;
		if ( next.view ) Page.moveOn( page , this.pathOf( page , next ) );
		if ( page.hears ) Frame.tell( { event: "changed" , docs: changed.map( ( { collection , id , file , deleted } ) => ( { collection , id , ...file && { file } , deleted: deleted === true } ) ) } );
		else Page.again( page );
	},

	tellDone( next , { label , names = [] , count = 0 , changed , isFinal = false } , direction , more = "" ) {
		const [ name ] = names;
		const others = Math.max( count , new Set( changed.map( ( { uuid } ) => uuid ) ).size ) - 1;
		const what = label ?? ( name && others > 0 ? Text.get( "undo.and_more" , { name , count: others } ) : name );
		const kind = `${direction === "undo" ? "undone" : "redone"}${what ? "_what" : ""}`;
		const text = Text.get( `undo.${kind}` , { what } );
		const from = next.is_here ? "" : ` ${Text.get( "undo.elsewhere" , { browser: next.browser } )}`;
		this.sayDone( `${text}${from}${more && ` ${more}`}` , direction , isFinal );
	},

	// sayDone offers the way back, unless there is none: nothing is shared again by a redo.
	sayDone( text , direction , isFinal = false ) {
		const [ other , where ] = [ this.other( direction ) , this.at ];
		if ( isFinal ) return this.say( text );
		this.say( text , { button: Text.get( `undo.${other}` ) , run: () => this.press( other , where ) } );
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

	// note remembers that something was saved here, with the action or actions that signed it. Without
	// `isSure` it may have changed nothing. `share` has who got something, what they had before, and of what.
	note( on , action , ids = [ action ] , isSure = true , share = null ) {
		const page = Sides.mainOf( on );
		page.undone = [];
		for ( const side of Sides.all( page ) ) {
			side.takesOthers = false;
			if ( side !== on ) this.change( side , ( acts ) => Object.assign( acts , { undone: [] , isOver: true } ) );
		}
		this.change( on , ( acts ) => {
			acts.isOver = false;
			this.last = Math.max( this.last + 1 , Date.now() );
			const had = acts.done.find( ( { name } ) => name === action );
			acts.done = [ ...acts.done.filter( ( one ) => one !== had ) , { name: action , order: this.last , ids: [ ...new Set( [ ...had?.ids ?? [] , ...ids ] ) ] , isSure: isSure || had?.isSure === true , shares: [ ...had?.shares ?? [] , ...share ? [ share ] : [] ] } ].slice( -this.KEPT );
			acts.undone = [];
		});
		// What it offers is about something before that, and it would hide what the page says.
		this.say( "" );
		if ( !page.done.some( ( one ) => one.action === action ) ) page.done.push( { action } );
	},

	// noteGiven is for a doc that went to another owner, which nobody takes back. What comes before it is
	// not what the person means with the next press.
	noteGiven( on , { part_of , action_id } = {} ) {
		const page = Sides.mainOf( on );
		if ( !page.done ) return;
		const action = part_of ?? action_id ?? Transport.newId();
		// The page names the action, so this is not where the shell keeps whom the person said yes to.
		page.gaveAway = ( page.gaveAway ?? new Set() ).add( action );
		page.done = [ ...page.done.filter( ( one ) => one.action !== action ) , { action } ];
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

	// change changes what the tab knows of its actions.
	change( page , work ) {
		const place = this.placeOf( page );
		const all = this.known();
		const acts = all[ place ] ?? { done: [] , undone: [] };
		work( acts );
		try { sessionStorage.setItem( this.KEY , JSON.stringify( { ...all , [ place ]: acts } ) ); } catch ( error ) { console.warn( error ); }
	},

	known() {
		try { return JSON.parse( sessionStorage.getItem( this.KEY ) ) ?? {}; } catch { return {}; }
	},

	// carry is for one that was taken back or done again, which `ids` signed. Only those count from then
	// on: what comes next is the way back from this, and not from what was before it.
	carry( page , action , ids , direction ) {
		const [ from , to ] = direction === "undo" ? [ "done" , "undone" ] : [ "undone" , "done" ];
		this.change( page , ( acts ) => {
			const had = acts[ from ].find( ( { name } ) => name === action );
			acts[ from ] = acts[ from ].filter( ( one ) => one !== had );
			acts.isOver = false;
			acts[ to ] = [ ...acts[ to ] , { name: action , order: had?.order , ids: ids.length > 0 ? ids : had?.ids ?? [] , isSure: true , shares: had?.shares ?? [] } ].slice( -this.KEPT );
		});
	},

	// isLast says whether an action is the last one here, signed all of these notes, and gave all of
	// `shares` to whoever had what the host says before that. No API key made what was done here.
	isLast( page , action , direction , notes , shares = [] ) {
		const acts = this.known()[ `${page.me?.id} ${page.app?.id}` ]?.[ direction === "undo" ? "done" : "undone" ] ?? [];
		const last = acts.slice( acts.findLastIndex( ( { isSure } ) => isSure ) ).find( ( { name } ) => name === action );
		const isSame = ( member , before , who , had ) => ListText.whoOf( member ) === ListText.whoOf( who ) && ( before && had ? ListText.isSameMember( { ...who , ...before , until: before.until ?? undefined } , { ...who , ...had } ) : !before && !had );
		const isGiven = ( { uuid , group , gave } ) => gave.every( ( member ) => last.shares?.some( ( one ) => one.of === ( group ?? uuid ) && one.who.some( ( { had , ...who } ) => isSame( member , member.before , who , had ) ) ) );
		return last !== undefined && notes.every( ( { action , right } ) => !right && last.ids.includes( action ) ) && shares.every( isGiven );
	},

	// lastOf gives what was done last in this tab, or null.
	lastOf( page ) {
		return this.known()[ `${page.me?.id} ${page.app?.id}` ]?.done.findLast( ( { isSure } ) => isSure ) ?? null;
	},

	// sharesOf gives what this tab knows that an action gave to others.
	sharesOf( page , action ) {
		return this.known()[ `${page.me?.id} ${page.app?.id}` ]?.done.find( ( { name } ) => name === action )?.shares ?? [];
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
