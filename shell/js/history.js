// The history of an app: what was done in it, how it was after each of that, and the way back
// to there. What the host cannot open is worked out here, from its notes.
const Past = {
	// How many actions it asks for at once.
	STEP: 50,
	// How long it waits for the page before to be gone, and how often it looks, in milliseconds.
	DRAWN: 3000,
	LOOK: 30,
	// What a page can still use when it shows how something was, besides what only reads docs
	// and files.
	READS: new Set( [ "files.get" , "files.list" , "files.trash" , "lambdas.status" , "lambdas.result" , "lambdas.jobs" , "lambdas.log" , "lambdas.follow" , "schedules.list" , "services.list" , "logs.write" , "people.me" , "people.find" , "docs.access" , "groups.list" , "groups.members" , "host.describe" ] ),
	// What the host is asked for as it was.
	AT: new Set( [ "files.list" , "files.details" , "files.read" ] ),

	// What can have been done to a doc besides changing it.
	KINDS: new Set( [ "made" , "deleted" , "restored" ] ),

	// What the panel lists: { page , filter , items , next }.
	list: null,
	// What the page shows: { base , instance , action , at , what , list , states }. It stays
	// while one goes from page to page of the same app.
	current: null,

	start() {
		const press = ( id , work ) => {
			const button = document.getElementById( id );
			button.addEventListener( "click" , () => this.busy( button , work ) );
		};
		press( "bar-history" , () => this.show() );
		press( "past-older" , () => this.step( 1 ) );
		press( "past-newer" , () => this.step( -1 ) );
		press( "past-back" , () => this.goBack() );
		press( "past-leave" , () => this.leave() );
	},

	// busy runs one thing at a time and says what went wrong, in the panel if that is open.
	async busy( button , work ) {
		if ( button?.disabled ) return;
		if ( button ) button.disabled = true;
		const problem = document.getElementById( "history-problem" );
		problem.textContent = "";
		try { await work(); } catch ( error ) {
			const text = Screen.sayingOf( error );
			if ( document.getElementById( "history" ).isOpen ) problem.textContent = text; else Undo.say( text );
		} finally {
			if ( button ) button.disabled = false;
		}
	},

	button( text , work , name ) {
		const button = Build.make( "button" , "btn btn-outline-secondary btn-sm" , text );
		button.type = "button";
		if ( name ) button.setAttribute( "aria-label" , `${text}: ${name}` );
		button.addEventListener( "click" , () => this.busy( button , work ) );
		return button;
	},

	// The panel.

	// open is for the shortcut and for a page.
	open() {
		return this.busy( null , () => this.show() );
	},

	async show() {
		const dialog = document.getElementById( "history" );
		if ( dialog.isOpen || document.querySelector( "dialog[open]" ) ) return;
		const page = Page.current;
		if ( page ) {
			await this.load( page , {} );
			if ( page !== Page.current ) return;
			this.draw();
		} else {
			if ( Shell.main ) return;
			await this.showSettings();
		}
		if ( !document.querySelector( "dialog[open]" ) ) dialog.show();
	},

	async load( page , filter ) {
		// `people` has the name of everybody who was in it once.
		const people = this.list?.page === page ? this.list.people : new Map();
		const list = { page , filter , items: [] , next: null , people };
		await this.more( list );
		this.list = list;
	},

	async more( list ) {
		const { to , doc , account } = list.filter;
		const page = Page.current ?? list.page;
		const answer = await Undo.ask( page , "actions.list" , { limit: this.STEP , before: list.next , to , account , ...doc && { collection: doc.collection , id: doc.id } } );
		await this.openNames( page , answer );
		await this.openPeople( page , answer.items , list.people );
		list.items.push( ...answer.items );
		// One that took something back is named after that, once the list has it.
		const known = new Map( list.items.map( ( item ) => [ item.action , item ] ) );
		for ( const item of list.items ) item.what = this.what( item , known.get( item.undoes?.action ) );
		list.next = answer.next;
	},

	// openNames opens what the notes of sealed docs say of them. One that does not open has no
	// name in the list.
	async openNames( page , { items , ...given } ) {
		const sealed = items.flatMap( ( item ) => item.docs.filter( ( { note } ) => note ).map( ( doc ) => ( { item , doc } ) ) );
		await Promise.all( [ ...Map.groupBy( sealed , ( { doc } ) => doc.collection ) ].map( async ( [ name , some ] ) => {
			try {
				const collection = Docs.collection( page , { collection: name } );
				const copy = Docs.copy( page , collection );
				await Docs.sync( page , collection );
				const proofs = copy.proofsOf( given );
				await Promise.all( some.map( async ( { item , doc } ) => {
					const known = copy.docs.get( doc.uuid )?.item;
					if ( !known ) return;
					const [ said ] = await copy.openNotes( known , [ doc.note ] , proofs );
					doc.name = said.name;
					const { kind } = said.changes.at( -1 ) ?? {};
					doc.kind = this.KINDS.has( kind ) ? kind : "changed";
					item.label ??= said.label ?? null;
				}));
			} catch ( error ) {
				if ( !( error instanceof HostError ) ) throw error;
				console.warn( "Some names in the history cannot be opened:" , error );
			}
		}));
	},

	// openPeople finds out who did something, and who got something.
	async openPeople( page , items , people ) {
		// Of what a lambda did where only lambdas write, nobody is told who started it.
		const others = items.filter( ( { is_own , account } ) => !is_own && account );
		const missing = [ ...new Set( others.map( ( { account } ) => account ) ) ].filter( ( id ) => !people.has( id ) );
		if ( missing.length > 0 ) {
			const names = await Sharing.names( await Sharing.open( page ) , missing );
			for ( const id of missing ) people.set( id , Sharing.nameOf( names , id ) );
		}
		for ( const item of others ) item.person = people.get( item.account );
		await Promise.all( items.filter( ( { shares } ) => shares?.length > 0 ).map( async ( item ) => { item.shared = await this.sharesOf( page , item.shares ); } ) );
	},

	// sharesOf says who got what.
	async sharesOf( page , shares ) {
		const [ { collection: name , id , uuid , group } ] = shares;
		const got = [ ...new Set( shares.flatMap( ( { gave } ) => gave.map( ( { account , group } ) => account ?? group ) ) ) ];
		const names = await Sharing.names( await Sharing.open( page ) , [ ...got , ...group ? [ group ] : [] ] );
		const said = { names: Sharing.join( got.map( ( id ) => Sharing.sayOf( names , id ) ) ) };
		if ( group ) return Text.get( "history.joined" , { ...said , group: Sharing.sayOf( names , group ) } );
		const doc = name && id && await this.nameOf( page , name , id , uuid );
		return doc ? Text.get( "history.shared_doc" , { ...said , name: doc } ) : Text.get( "history.shared" , said );
	},

	// nameOf gives what a doc is called now, or nothing if it is not there.
	async nameOf( page , name , id , uuid ) {
		const collection = Docs.collection( page , { collection: name } );
		try {
			const item = await Sharing.itemOf( page , collection , id );
			if ( item.uuid !== uuid ) return "";
			const copy = Docs.copy( page , collection );
			return Fields.nameOf( item.sealed ? copy.dataOf( copy.docs.get( uuid ) ) : item.data , collection.name_field );
		} catch ( error ) {
			if ( !( error instanceof HostError ) ) throw error;
			return "";
		}
	},

	// what says what an action did, in a few words. `undone` is the one that it took back.
	what( { label , docs , doc_count , file_count , undoes , back_to , shared } , undone = null ) {
		if ( back_to ) return Text.get( "history.went_back" , { time: Build.time( back_to ) } );
		const name = docs.find( ( { name } ) => name )?.name;
		const more = doc_count - 1;
		const usual = doc_count === 0 && file_count > 0 ? Text.get( "history.files" ) : Text.get( "history.something" );
		const what = label || shared || ( name && more > 0 ? Text.get( "undo.and_more" , { name , count: more } ) : name ) || usual;
		return undoes ? Text.get( undoes.direction === "undo" ? "history.undid" : "history.redid" , { what: undone ? this.what( undone ) : what } ) : what;
	},

	from( { at , is_here , browser , person , through } ) {
		if ( through ) return Text.get( "history.through" , { time: Build.time( at ) , name: through } );
		if ( person ) return Text.get( "history.from" , { time: Build.time( at ) , browser: person } );
		return is_here || !browser ? Build.time( at ) : Text.get( "history.from" , { time: Build.time( at ) , browser } );
	},

	put( ...shown ) {
		document.getElementById( "history-list" ).replaceChildren( ...shown.filter( Boolean ) );
	},

	draw() {
		const { list } = this;
		const { page , filter , items , next } = list;
		const again = async ( changed ) => {
			await this.load( page , { ...filter , ...changed } );
			this.draw();
		};
		const day = Build.input( filter.day ?? "" , "date" );
		// All of that day counts, as it is here.
		day.addEventListener( "change" , () => this.busy( null , () => again( { day: day.value , to: day.value ? new Date( `${day.value}T23:59:59` ).toISOString() : undefined } ) ) );
		const only = filter.doc && Build.make( "div" , "shell-between mb-2" , Build.make( "strong" , "" , Text.get( "history.doc" , { name: filter.doc.name || Text.get( "history.something" ) } ) ) , this.button( Text.get( "history.all" ) , () => again( { doc: undefined } ) ) );
		const more = next !== null && Build.buttons( this.button( Text.get( "history.more" ) , async () => {
			await this.more( list );
			this.draw();
		}));
		// Whoever did nothing here yet is not in it.
		const { people } = list;
		const who = Build.select( [ [ "" , Text.get( "history.everybody" ) ] , [ page.me.id , Text.get( "history.only_me" ) ] , ...people ] , filter.account ?? "" );
		who.addEventListener( "change" , () => this.busy( null , () => again( { account: who.value || undefined } ) ) );
		const filters = Build.make( "div" , "shell-filter" , Build.field( Text.get( "history.until" ) , day ) , people.size > 0 && Build.field( Text.get( "history.who" ) , who ) );
		this.put( filters , only , Build.rows( items.map( ( item ) => this.row( list , item , again ) ) , Text.get( "history.empty" ) ) , more );
	},

	row( list , item , again ) {
		const { what , docs , doc_count , is_undone , can_visit } = item;
		const [ doc ] = docs;
		const buttons = [
			can_visit && this.button( Text.get( "history.look" ) , () => this.visit( list , item ) , what ),
			doc && doc_count === 1 && !list.filter.doc && this.button( Text.get( "history.only" ) , () => again( { doc } ) , what ),
		];
		// What it says already, or what is about more than that, needs no word for it.
		const kind = doc?.kind && doc_count === 1 && !item.label && !item.shared && !item.undoes && !item.back_to && Text.get( `history.was_${doc.kind}` );
		return Build.row( { icon: item.back_to || item.undoes ? "arrow-counterclockwise" : "clock-history" , name: what , details: [ kind , this.from( item ) , is_undone && Text.get( "history.is_undone" ) ] , buttons } );
	},

	// How it was.

	// visit shows the app as it was after an action.
	async visit( list , item ) {
		const page = Page.current;
		if ( !page || page.isLeaving ) return;
		if ( Files.uploads > 0 ) throw Docs.failure( 409 , "busy" , Text.get( "history.busy" ) );
		// Nothing can be saved from there.
		if ( !await Shell.mayLose() ) return;
		await Docs.settle();
		// The host can have swept something since then.
		await Promise.all( page.collections.map( async ( { name } ) => {
			const { error , status } = await Page.send( page , { verb: "docs.list" , input: { collection: name , limit: 1 , at: item.action } } );
			if ( error?.code === "not_kept" ) throw new HostError( status , error );
		}));
		if ( page !== Page.current ) return;
		this.current = { base: page.base , account: page.me.id , action: item.action , at: item.at , what: item.what , list , states: new Map() };
		document.getElementById( "history" ).close();
		this.join( page );
		await this.redraw( page );
	},

	// join is for a page that opens. It shows how it was too, if it is one of the same app.
	join( page ) {
		const isSame = this.current?.base === page.base && this.current.account === page.me.id;
		if ( !isSame ) this.current = null;
		page.past = this.current;
		this.showLine();
	},

	forget() {
		this.current = null;
		if ( Page.current ) Page.current.past = null;
		this.showLine();
	},

	showLine() {
		const past = Page.current?.past;
		document.getElementById( "past" ).hidden = !past;
		if ( past ) document.getElementById( "past-text" ).textContent = Text.get( "history.at" , { time: Build.time( past.at ) , what: past.what } );
	},

	// redraw loads the page again, at the place where it was.
	async redraw( page ) {
		// The one before may still be there until this one is drawn.
		for ( const end = Date.now() + this.DRAWN; Frame.old && Date.now() < end; ) await Undo.wait( this.LOOK );
		if ( page === Page.current ) await Frame.again( ( place ) => { page.place = place; } );
	},

	async step( by ) {
		const { list , action } = Page.current?.past ?? {};
		if ( !list ) return;
		let at = list.items.findIndex( ( one ) => one.action === action );
		do {
			at += by;
			// After the last action is what is there now.
			if ( at < 0 ) return this.leave();
			if ( at === list.items.length && list.next !== null ) await this.more( list );
			if ( at >= list.items.length ) return Undo.say( Text.get( "history.oldest" ) );
		} while ( !list.items[ at ].can_visit );
		await this.visit( list , list.items[ at ] );
	},

	async leave() {
		const page = Page.current;
		if ( page && !await Shell.mayLose() ) return;
		this.forget();
		if ( page ) await this.redraw( page );
	},

	// refuse gives the answer to something that a page cannot do while it shows how it was.
	refuse( page , verb ) {
		if ( !page.past || verb.startsWith( "page." ) || Docs.READS.has( verb ) || this.READS.has( verb ) ) return null;
		return Transport.failed( 409 , "in_the_past" , Text.get( "history.in_the_past" ) );
	},

	// inputOf says to the host of when it is asked.
	inputOf( page , verb , input ) {
		return page.past && this.AT.has( verb ) ? { ...input , at: page.past.action } : input;
	},

	// Reading docs as they were.

	async read( page , collection , verb , input ) {
		const { past } = page;
		// What was deleted since then is there, and nothing else can come back now.
		if ( verb === "docs.trash" || verb === "docs.copies" ) return { result: { items: [] , next: "" } };
		if ( await Docs.isPlain( page , collection ) ) {
			const envelope = await Page.send( page , { verb , input: { ...input , at: past.action } } );
			if ( envelope.error?.code !== "end_to_end" ) {
				for ( const item of envelope.result?.items ?? [ envelope.result ] ) if ( item?.mode ) item.mode = "host-readable";
				return { envelope };
			}
			Docs.copy( page , collection ).hasSealed = true;
		}
		return { result: await Docs[ verb.slice( "docs.".length ) ]( page , collection , input , await this.stateOf( page , collection ) ) };
	},

	// stateOf gives the docs of a collection as they were. It is worked out once, as it does not
	// change any more.
	stateOf( page , collection ) {
		const { states , action } = page.past;
		const { id } = collection;
		if ( !states.has( id ) ) states.set( id , this.makeState( page , collection , action ).catch( ( error ) => { states.delete( id ); throw error; } ) );
		return states.get( id );
	},

	async makeState( page , collection , action ) {
		const { docs , given , time , copy } = await this.since( page , collection , action );
		const at = Date.parse( time );
		const changed = new Map( docs.map( ( one ) => [ one.uuid , one ] ) );
		const state = { docs: new Map() , ids: new Map() , find( id ) { return this.docs.get( this.ids.get( id ) ) ?? null; } , dataOf: ( { data } ) => data , isThere: () => true };
		const proofs = copy.proofsOf( given );
		await Promise.all( [ ...copy.docs.values() ].map( async ( known ) => {
			const { item } = known;
			const one = changed.get( item.uuid );
			let shown = null;
			if ( one ) shown = await this.before( copy , known , one , proofs , at );
			else if ( collection.is_throwaway ? copy.isThere( known ) : !item.deleted && !item.expired ) shown = { item , data: copy.dataOf( known ) };
			if ( !shown || !collection.is_throwaway && this.isOver( copy , shown.item , at ) ) return;
			state.docs.set( item.uuid , shown );
			state.ids.set( item.id , item.uuid );
		}));
		return state;
	},

	isOver( { deleteAfter } , { delete_at , changed_at } , at ) {
		const ends = [ delete_at && Date.parse( delete_at ) , deleteAfter && Date.parse( changed_at ) + deleteAfter * 1000 ].filter( Boolean );
		return ends.length > 0 && Math.min( ...ends ) <= at;
	},

	// since asks what changed in a collection after an action, along with the newest state of
	// all of it.
	async since( page , collection , action , isWith = false ) {
		const copy = Docs.copy( page , collection );
		for ( const end = Date.now() + Undo.TRY_FOR; ; ) {
			await Docs.sync( page , collection );
			const { position } = copy;
			const [ docs , given ] = [ [] , {} ];
			let [ time , cursor ] = [ "" , "" ];
			do {
				const part = await Undo.ask( page , "docs.since" , { collection: collection.name , at: action , cursor , ...isWith && { with_it: true } } );
				if ( part.next && !( part.next > cursor ) ) throw copy.bad( part.next );
				docs.push( ...part.docs );
				Copy.joinProofs( given , part );
				( { time , next: cursor } = part );
			} while ( cursor );
			await Docs.sync( page , collection );
			// Something that was saved meanwhile may be in only one of them.
			if ( copy.position === position ) return { docs , given , time , copy };
			if ( Date.now() > end ) throw Undo.changed();
		}
	},

	// checkWhole refuses notes with one left out. Each change has a note, and they begin with the last.
	checkWhole( copy , item , id , notes ) {
		if ( !item || !Array.isArray( notes ) || notes.some( ( { revision } , index ) => revision !== item.revision - index ) ) throw copy.bad( id );
	},

	// before gives a doc as it was before the changes in its notes, or null if it was not there.
	async before( copy , known , { state , notes , was , ended_at , is_cut } , proofs , at ) {
		const { item } = known;
		if ( !item.sealed ) {
			if ( state === undefined || state && ( state.uuid !== item.uuid || state.sealed ) ) throw copy.bad( item.id );
			return state && { item: state , data: Fields.read( state.data ) };
		}
		this.checkWhole( copy , item , item.id , notes );
		// It was not shared with this account yet.
		if ( is_cut ) return null;
		const wasThere = !item.deleted && ( !item.expired || Date.parse( ended_at ) > at );
		if ( notes.length === 0 ) return wasThere ? { item , data: copy.dataOf( known ) } : null;
		if ( item.deleted && was?.revision !== item.revision - 1 ) throw copy.bad( item.id );
		const opened = await copy.openNotes( item , notes , proofs );
		const data = item.deleted ? await copy.openOld( was , proofs ) : copy.dataOf( known );
		// One that brought it back is none, if its time was not over yet then.
		const isAfter = ( index ) => notes[ index ].ended_at && Date.parse( notes[ index ].ended_at ) > at;
		const changes = opened.flatMap( ( { changes } , index ) => changes.filter( ( { kind } ) => kind !== "restored" || !isAfter( index ) ).reverse() );
		const back = Back.take( changes , wasThere , data );
		if ( back.clashes.length > 0 ) throw copy.bad( item.id );
		const oldest = notes.at( -1 );
		if ( !back.isThere || oldest.revision === 1 ) return null;
		const { delete_at , deleted , expired , ...rest } = item;
		return { item: { ...rest , revision: oldest.revision - 1 , changed_at: oldest.changed_at , ...oldest.changed_by && { by: oldest.changed_by } , ...oldest.delete_at.before && { delete_at: oldest.delete_at.before } } , data: back.data };
	},

	// itemOf gives what a doc is now that had an ID then. The keys of its files are in there.
	async itemOf( page , collection , id ) {
		const doc = ( await this.stateOf( page , collection ) ).find( id );
		if ( !doc ) throw Docs.noDoc();
		return Docs.copy( page , collection ).docs.get( doc.item.uuid ).item;
	},

	// Going back.

	async goBack() {
		const page = Page.current;
		if ( !page?.past ) return;
		const { action , at } = page.past;
		let plan = await this.plan( page , action , false );
		if ( plan.hasOthers ) {
			const isAll = await Ask.show( Text.get( "history.back" ) , Text.get( "history.question_others" ) , Text.get( "history.everyones" ) , Text.get( "history.only_mine" ) );
			if ( page !== Page.current ) return;
			if ( isAll ) plan = await this.plan( page , action , true );
		}
		const { parts , clashes , asked , doubtful , ending , isOutside , everyone } = plan;
		const count = parts.reduce( ( sum , part ) => sum + part.count , 0 );
		if ( count === 0 ) return Undo.say( Text.get( everyone ? "history.nothing_at_all" : "history.nothing" ) );
		const names = [ ...new Set( clashes.map( ( { name } ) => name || Text.get( "undo.something" ) ) ) ];
		const shown = names.slice( 0 , Undo.NAMES ).map( ( name ) => `“${name}”` ).join( ", " );
		const more = names.length - Undo.NAMES;
		const gone = [ ...asked.values() ].filter( ( { isDeleted } ) => isDeleted );
		const lines = [
			Text.get( count === 1 ? "history.question_one" : "history.question" , { count , app: page.app.name } ),
			names.length > 0 && Text.get( "history.question_clash" , { names: more > 0 ? Text.get( "undo.and_more" , { name: shown , count: more } ) : shown } ),
			isOutside && Text.get( "history.question_outside" ),
			gone.length > 0 && Text.get( "undo.other_deletes" , { names: Undo.namesOf( gone.map( ( { name } ) => name || Text.get( "undo.something" ) ) ) } ),
			doubtful.size > 0 && Text.get( "history.question_doubtful" , { names: Undo.namesOf( [ ...doubtful.values() ].map( ( name ) => name || Text.get( "undo.something" ) ) ) } ),
			...[ ...ending.values() ].map( ( { name , endsAt } ) => Text.get( "undo.ends" , { name: name || Text.get( "undo.something" ) , time: Build.time( endsAt ) } ) ),
			Text.get( "history.question_undo" ),
		];
		const isYes = await Ask.show( Text.get( "history.back" ) , lines.filter( Boolean ).join( "\n" ) , Text.get( "history.back" ) , Text.get( "ask.not_now" ) );
		if ( !isYes || page !== Page.current ) return;
		// Each page of the app does it for the collections that it lists, as one action.
		let done = 0;
		const where = Undo.where( page );
		for ( const part of parts.filter( ( part ) => part.count > 0 ).reverse() ) {
			const group = { part_of: Transport.newId() , view: part.view , ids: [] };
			let isWhole = false;
			try {
				await this.takeOpen( part , action , group , everyone );
				for ( const name of part.sealed ) await this.takeSealed( part.page , name , action , group , everyone , asked );
				isWhole = true;
			} finally {
				// If it breaks off, what was saved until then can still be taken back.
				if ( part.page === page && group.ids.length > 0 ) Undo.note( page , group.part_of , group.ids , isWhole );
			}
			done++;
		}
		if ( page !== Page.current ) return;
		await this.leave();
		const undo = async () => { for ( ; done > 0 && await Undo.press( "undo" , where ); done-- ); };
		Undo.say( Text.get( "history.done" , { time: Build.time( at ) } ) , { button: Text.get( "undo.undo" ) , run: undo } );
	},

	// plan finds out what would change, also in the collections that only other pages list. With
	// `everyone`, what others did goes back too.
	async plan( page , action , everyone ) {
		const [ parts , clashes , done , views , asked , doubtful , ending ] = [ [] , [] , [] , new Set() , new Map() , new Map() , new Map() ];
		let [ isOutside , hasOthers ] = [ false , false ];
		const left = [ { page , view: Page.addressOf( page ) } ];
		while ( left.length > 0 ) {
			const { page: one , view } = left.shift();
			const look = await Undo.ask( one , "actions.look_back" , { action , done , everyone } );
			let { count } = look;
			clashes.push( ...look.clashes );
			for ( const name of look.sealed ) {
				const collection = name;
				const { made , told , cut , isOthers } = await this.workOn( one , name , action , everyone );
				await this.isAsShown( one , Docs.collection( one , { collection: name } , true ) , made , told , cut );
				hasOthers ||= isOthers;
				count += made.filter( ( { seal } ) => seal ).length;
				clashes.push( ...made.flatMap( ( { clashes } ) => clashes ) );
				for ( const { uuid , name , isDeleted , becomes , isDoubtful , endsAt } of made.filter( ( { seal } ) => seal ) ) {
					asked.set( uuid , { page: one , collection , name , isDeleted , becomes , isDoubtful , endsAt } );
					if ( isDoubtful ) doubtful.set( uuid , name );
					if ( endsAt ) ending.set( uuid , { name , endsAt } );
				}
			}
			parts.push( { page: one , view , count , sealed: look.sealed , done: [ ...done ] } );
			isOutside ||= look.is_outside;
			hasOthers ||= look.has_others;
			done.push( ...one.collections.filter( ( { access } ) => access === "write" ).map( ( { name } ) => name ) );
			for ( const other of look.elsewhere ) {
				if ( views.has( other ) ) continue;
				views.add( other );
				try {
					const opened = await Page.openApart( ( page.base + other ).replace( /\/$/ , "" ) || "/" , page.me.id );
					if ( opened.isApart ) left.push( { page: opened , view: other } );
				} catch ( error ) {
					// The app has no such page any more.
					if ( ![ "not_found" , "other_account" ].includes( error.code ) ) throw error;
				}
			}
		}
		return { parts , clashes , asked , doubtful , ending , isOutside , hasOthers , everyone };
	},

	// actOf gives the next action of a group, and notes its ID there.
	actOf( { ids , ...group } ) {
		const action_id = Transport.newId();
		ids.push( action_id );
		return { ...group , action_id };
	},

	// takeOpen has the host do it with what it can open.
	async takeOpen( { page , done } , action , group , everyone ) {
		let cursor;
		do {
			const answer = await Undo.ask( page , "actions.go_back" , { action , done , cursor , everyone } , this.actOf( group ) );
			cursor = answer.next;
		} while ( cursor );
	},

	// workOn says what the sealed docs of a collection would be that this account can change. `told` has all
	// docs of which the host said that they changed, and `cut` those that it says this account did not have yet.
	async workOn( page , name , action , everyone ) {
		const collection = Docs.collection( page , { collection: name } , true );
		const { docs , given , copy } = await this.since( page , collection , action );
		const checked = new Map();
		const canChange = ( { uuid } ) => {
			const list = copy.docs.get( uuid )?.item.list;
			return !list || copy.lists.rights( list.id )?.can === "change";
		};
		for ( const { uuid , notes } of docs ) if ( notes ) this.checkWhole( copy , copy.docs.get( uuid )?.item , uuid , notes );
		// Under a list its signature says whose a note is, and not the host.
		if ( docs.some( ( { notes = [] } ) => notes.some( ( { is_own , list , by } ) => is_own && list && by !== page.me.id ) ) ) throw copy.bad( name );
		const own = docs.filter( canChange ).map( ( one ) => ( { ...one , collection: name , notes: ( one.notes ?? [] ).filter( ( { is_own } ) => everyone || is_own ) } ) ).filter( ( { notes } ) => notes.length > 0 );
		const isWhole = new Set( own.filter( ( { uuid , notes } ) => docs.find( ( one ) => one.uuid === uuid ).notes.length === notes.length ).map( ( { uuid } ) => uuid ) );
		const made = await Promise.all( own.map( async ( one ) => Object.assign( await Undo.work( page , one , given , checked , true ) , { isWhole: isWhole.has( one.uuid ) } ) ) );
		const cut = new Set( docs.filter( ( { is_cut } ) => is_cut ).map( ( { uuid } ) => uuid ) );
		const told = new Set( docs.filter( ( { uuid , notes } ) => !notes || notes.length > 0 || cut.has( uuid ) ).map( ( { uuid } ) => uuid ) );
		// The host says whose they are. So the person hears of all that would stay as it is.
		const isOthers = docs.some( ( one ) => canChange( one ) && one.notes?.some( ( { is_own } ) => !is_own ) );
		return { made , told , cut , isOthers };
	},

	// isAsShown refuses a doc that would become something else than what the page showed of it, where all of
	// its changes go back. It also refuses if the host leaves out one that the page showed as something else.
	async isAsShown( page , collection , made , told , cut ) {
		const state = await this.current?.states.get( collection.id );
		for ( const { uuid , seal , copy , isWhole , clashes , isDeleted , becomes } of made ) {
			const shown = state?.docs.get( uuid );
			if ( shown && seal && isWhole && clashes.length === 0 && ( isDeleted || Fields.plain( shown.data ) !== becomes ) ) throw copy.bad( uuid );
		}
		if ( !state || collection.is_throwaway ) return;
		const copy = Docs.copy( page , collection );
		for ( const uuid of cut ) if ( state.docs.get( uuid ) ) throw copy.bad( uuid );
		for ( const [ uuid , known ] of copy.docs ) {
			const { item } = known;
			if ( told.has( uuid ) || !item.sealed || item.deleted || item.expired || item.lost ) continue;
			const shown = state.docs.get( uuid );
			if ( shown ? Fields.plain( shown.data ) !== Fields.plain( copy.dataOf( known ) ) : !this.isOver( copy , item , Date.parse( this.current.at ) ) ) throw copy.bad( item.id );
		}
	},

	// areDone says whether every doc that the person was asked about is now what the question was about.
	areDone( page , name , asked , saved ) {
		const copy = Docs.copy( page , Docs.collection( page , { collection: name } , true ) );
		return [ ...asked ].every( ( [ uuid , one ] ) => {
			if ( one.page !== page || one.collection !== name || saved.has( uuid ) ) return true;
			const known = copy.docs.get( uuid );
			const isThere = Boolean( known ) && !known.item.deleted && !known.item.expired;
			return one.isDeleted ? !isThere : isThere && Fields.plain( copy.dataOf( known ) ) === one.becomes;
		});
	},

	// takeSealed saves that. The person said yes to what is in `asked`, and to no more, whatever the host
	// says since then. What was saved before something broke off is not different any more, so it can begin again.
	async takeSealed( page , name , action , group , everyone , asked ) {
		const saved = new Set();
		for ( const end = Date.now() + Undo.TRY_FOR; ; ) {
			const left = ( await this.workOn( page , name , action , everyone ) ).made.filter( ( { seal } ) => seal );
			const isAsked = ( { uuid , isDeleted , becomes , isDoubtful , endsAt } ) => {
				const one = asked.get( uuid );
				return one && one.isDeleted === isDeleted && one.becomes === becomes && ( one.isDoubtful || !isDoubtful ) && ( !endsAt || one.endsAt === endsAt );
			};
			// Somebody else can have changed it too.
			if ( !left.every( isAsked ) ) throw Undo.changed();
			// The ID of a doc is free only once that is deleted which has it now.
			left.sort( ( one , other ) => Number( other.isDeleted ) - Number( one.isDeleted ) );
			try {
				while ( left.length > 0 ) {
					const act = this.actOf( group );
					const batch = await Undo.batchOf( left , act );
					const { results } = await Undo.ask( page , "docs.batch" , { changes: batch.map( ( { entry } ) => entry ) , back_to: action } , act );
					for ( const [ at , { uuid , item , copy } ] of batch.entries() ) {
						copy.learn( item , results[ at ] );
						saved.add( uuid );
					}
				}
				// The host can have left something out.
				if ( !this.areDone( page , name , asked , saved ) ) throw Object.assign( Undo.changed() , { isLast: true } );
				return;
			} catch ( error ) {
				if ( error.code !== "changed" || error.isLast || Date.now() > end ) throw error;
				if ( error.details.key_number ) await Keys.of( page.me.id , true );
				await Undo.wait( Undo.WAIT );
			}
		}
	},

	// The host's own screens.

	async showSettings() {
		let items = [];
		try {
			( { items } = await Transport.send( "settings.changes" ) );
		} catch ( error ) {
			if ( ![ "not_allowed" , "not_signed_in" ].includes( error.code ) ) throw error;
		}
		const newest = items[ 0 ]?.number;
		this.put( Build.rows( items.map( ( item ) => this.setting( item , newest ) ) , Text.get( "history.empty" ) ) );
	},

	setting( { number , kind , what , name , is_undone , ...item } , newest ) {
		const said = Text.get( `history.${what}` , { kind: Text.get( `history.kind_${kind}` ) , name } );
		const goBack = async () => {
			document.getElementById( "history" ).close();
			if ( !await Manage.canLeave() ) return;
			const time = Build.time( item.at );
			if ( !await Ask.show( Text.get( "history.back" ) , Text.get( "history.settings_question" , { time } ) , Text.get( "history.back" ) , Text.get( "ask.not_now" ) ) ) return;
			const { passed } = await this.takeSettings( "undo" , number );
			Undo.say( [ Text.get( "history.done" , { time } ) , passed > 0 && Text.get( "history.passed" , { count: passed } ) ].filter( Boolean ).join( " " ) , { button: Text.get( "undo.undo" ) , run: () => this.busy( null , () => this.takeSettings( "redo" , newest ) ) } );
		};
		const buttons = [ number !== newest && !is_undone && this.button( Text.get( "history.back" ) , goBack , said ) ];
		return Build.row( { icon: "sliders" , name: said , details: [ this.from( item ) , is_undone && Text.get( "history.is_undone" ) ] , buttons } );
	},

	async takeSettings( direction , to ) {
		const done = await Transport.send( "settings.undo" , { direction , to } );
		// What the screen shows is from before.
		await Shell.open();
		return done;
	},
};
