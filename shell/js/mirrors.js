// Mirrors: docs that are in two accounts and follow each other. The host does it with docs that it can
// read. Of any other one a browser of each side takes the turns of that side: it opens what the other
// side said, puts both together by the rules in turns.js, and seals what comes out for both.
const Mirrors = {
	HEADING: "mirrors.heading",
	isOwn: true,

	// How often it asks for work while there is a mirror, in milliseconds, also in a hidden tab.
	EVERY: 10_000,
	HIDDEN: 60_000,
	// How often it asks again at once because there was something to do.
	ROUNDS: 20,
	// How often one doc is looked at again after its files came.
	TRIES: 5,
	// How many IDs the host is asked for at once.
	IDS: 1000,

	isWatching: false,
	// The doc that a page asked to copy, for the next look at the screen.
	wanted: null,

	// The screen.

	// button leads to a mirror of one doc, from where somebody would copy it.
	button( wanted ) {
		return Build.buttons( Build.button( Text.get( "mirrors.instead" ) , () => {
			this.wanted = wanted;
			return Shell.visit( "/_host/mirrors" );
		}));
	},

	async show() {
		const wanted = this.wanted;
		this.wanted = null;
		const [ { items } , { items: accounts } ] = await Promise.all( [ Transport.send( "mirrors.list" ) , Transport.send( "accounts.list" ) ] );
		const own = accounts.filter( ( { is_over } ) => !is_over );
		const asks = items.filter( ( one ) => this.sidesOf( one ).length > 0 );
		const others = items.filter( ( one ) => !asks.includes( one ) );
		return [
			Build.line( Text.get( "mirrors.body" ) , "mb-3" ),
			...asks.map( ( one ) => this.asked( one ) ),
			others.length > 0 && Build.card( Text.get( "mirrors.there" ) , Build.rows( others.map( ( one ) => this.row( one ) ) , "" ) ),
			own.length > 0 && Build.card( Text.get( "mirrors.offer" ) , await this.form( own , wanted ) ),
		];
	},

	// done stays on the page, with what there is now, because a mirror goes on.
	async done( text ) {
		const turn = Shell.turn;
		const shown = await this.show();
		if ( turn !== Shell.turn ) return;
		Manage.put( Text.get( this.HEADING ) , shown );
		Manage.tell( text );
	},

	// sidesOf gives the sides for which this person still has to say yes.
	sidesOf( one ) {
		return one.state === "going" ? [] : [ one.from , one.to ].filter( ( end ) => end.is_mine && !end.said_yes );
	},

	wayOf( { from , to , two_way } ) {
		return Text.get( two_way ? "mirrors.both_ways" : "mirrors.one_way" , { from: Copies.sideOf( from ) , to: Copies.sideOf( to ) } );
	},

	// nameOf says what it is of, by the text that both say yes to. The other one chose the name in it.
	nameOf( one ) {
		const { what , name , collection } = this.read( one.text );
		if ( what.kind === "all" ) return Text.get( "mirrors.all" );
		return Text.get( `mirrors.of_${what.kind}` , { name: what.kind === "collection" ? collection : name } );
	},

	// asked is for one that needs a yes.
	asked( one ) {
		const { from_opens , to_opens } = this.read( one.text );
		const opens = one.to.is_mine ? from_opens : to_opens;
		const rows = one.covers.map( ( { collection , goes , comes , is_missing } ) => Build.row( { icon: "collection" , name: collection , details: [
			Text.get( "mirrors.goes" , { count: goes , name: one.to.name } ),
			one.two_way && Text.get( "mirrors.comes" , { count: comes , name: one.from.name } ),
			is_missing && Text.get( "mirrors.is_missing" ),
		]}));
		const yes = Build.button( Text.get( "mirrors.yes" ) , async () => {
			for ( const end of this.sidesOf( one ) ) await this.accept( one , end );
			await this.done( Text.get( "mirrors.said_yes" ) );
		} , "btn-primary" );
		return Build.card( this.nameOf( one ),
			Build.line( this.wayOf( one ) , "mb-2" ),
			one.state === "paused" && Build.line( Text.get( "mirrors.was_paused" ) , "mb-2" ),
			Build.line( Text.get( one.two_way ? "mirrors.help_both" : "mirrors.help_one" ) , "mb-2" ),
			opens.length > 0 && Build.line( Text.get( "mirrors.reads" , { names: opens.join( ", " ) } ) , "mb-2" ),
			Build.line( Text.get( "mirrors.keeps" ) , "mb-2" ),
			one.state === "offered" && Build.rows( rows , Text.get( "mirrors.nothing_yet" ) ),
			Build.buttons( yes , this.end( one , false , "mirrors.no" ) ) );
	},

	row( one ) {
		const waits = [ [ one.from , one.waits_for_from ] , [ one.to , one.waits_for_to ] ].filter( ( [ , count ] ) => count > 0 );
		const states = {
			offered: () => [ one.from , one.to ].filter( ( { said_yes } ) => !said_yes ).map( ( { name } ) => Text.get( "mirrors.waits_yes" , { name } ) ),
			paused: () => [ Text.get( "mirrors.was_paused" ) ],
			going: () => [
				one.in_step ? Text.get( "mirrors.in_step" , { time: Build.time( one.in_step ) } ) : Text.get( "mirrors.begins" ),
				...waits.map( ( [ { name } , count ] ) => Text.get( "mirrors.waits_browser" , { count , name } ) ),
				one.waits_for_host > 0 && Text.get( "mirrors.waits_host" , { count: one.waits_for_host } ),
			],
		};
		const hasCopies = one.to.is_mine || one.from.is_mine && one.two_way;
		const buttons = [ this.end( one , false , one.state === "offered" ? "mirrors.take_back" : "mirrors.end" ) , one.state !== "offered" && hasCopies && this.end( one , true , "mirrors.end_trash" ) ];
		return Build.row( { icon: "arrow-left-right" , name: this.nameOf( one ) , details: [ this.wayOf( one ) , ...states[ one.state ]() ] , problem: one.is_behind && Text.get( "mirrors.is_behind" ) , buttons } );
	},

	end( one , trash , text ) {
		return Build.button( Text.get( text ) , async () => {
			const isGoing = one.state !== "offered";
			if ( isGoing && !await Ask.show( Text.get( "mirrors.end_heading" ) , Text.get( trash ? "mirrors.end_trash_text" : "mirrors.end_text" ) , Text.get( text ) , Text.get( "ask.no" ) ) ) return;
			const { sealed } = await Transport.send( "mirrors.end" , { id: one.id , trash } );
			// The host deletes nothing that it cannot read.
			for ( const [ account , docs ] of Map.groupBy( sealed , ( one ) => one.account ) ) {
				const page = await Page.openAccount( account );
				const act = { action_id: Transport.newId() };
				for ( const { collection , id } of docs ) await Arriving.use( page , "docs.delete" , { collection , id } , act );
			}
			await this.done( Text.get( isGoing ? "mirrors.ended" : "mirrors.gone" ) );
		});
	},

	// Offering.

	async form( own , wanted ) {
		const from = Build.select( own.map( ( { id , name , instance } ) => [ id , `${name} · ${instance.name}` ] ) , wanted?.account ?? own[ 0 ].id );
		const holder = Build.make( "div" );
		const draw = async () => {
			const account = from.value;
			const [ choices , { items: people } ] = await Promise.all( [ Copies.choices( account , wanted ) , Transport.send( "mirrors.people" , { from: account } ) ] );
			for ( const [ instance , some ] of Map.groupBy( people , ( one ) => one.instance.id ) ) await Called.hear( instance , some );
			if ( account === from.value ) holder.replaceChildren( this.pick( account , choices , people ) );
		};
		from.addEventListener( "change" , () => { draw().catch( ( error ) => Screen.explain( error ) ); } );
		await draw();
		return Build.make( "div" , "" , own.length > 1 && Build.field( Text.get( "copies.from" ) , from ) , holder );
	},

	pick( from , choices , people ) {
		if ( people.length === 0 ) return Build.empty( Text.get( "mirrors.nobody" ) );
		const what = Build.select( choices.map( ( { label } , at ) => [ String( at ) , label ] ) , "0" );
		const to = Copies.receiver( people );
		const way = Build.select( [ [ "one" , Text.get( "mirrors.only_there" ) ] , [ "two" , Text.get( "mirrors.and_back" ) ] ] , "one" );
		const personOf = () => people.find( ( { id } ) => id === to.value );
		const fit = () => {
			const canBoth = personOf().can_two_way;
			way.options[ 1 ].disabled = !canBoth;
			if ( !canBoth ) way.value = "one";
		};
		to.addEventListener( "change" , fit );
		fit();
		const offer = Build.button( Text.get( "mirrors.send" ) , async () => {
			const choice = choices[ Number( what.value ) ];
			const isGoing = await this.offer( from , personOf() , choice.what , choice.name , way.value === "two" );
			await this.done( Text.get( isGoing ? "mirrors.said_yes" : "mirrors.offered" ) );
		} , "btn-primary" );
		return Build.make( "div" , "" , Build.field( Text.get( "mirrors.what" ) , what ) , Build.field( Text.get( "mirrors.to" ) , to ) , Build.field( Text.get( "mirrors.way" ) , way ) , Build.line( Text.get( "mirrors.keeps" ) ) , Build.buttons( offer ) );
	},

	// offer makes one, with the yes of this person. It says whether that was all that it needs.
	async offer( from , to , what , name , two_way ) {
		await Called.sure( null , [ to.id ] );
		const sent = JSON.stringify( what );
		const { id , text } = await Transport.send( "mirrors.offer" , { from , to: to.id , what: sent , name , two_way } );
		try {
			const agreed = JSON.parse( text );
			// The host puts the text together.
			if ( agreed.what !== sent || agreed.name !== name.trim() || agreed.two_way !== two_way ) throw new CannotOpen();
			const one = { id , text , from: { id: from , name: "" } , to };
			await this.accept( one , one.from );
			// Both accounts are this person's.
			if ( to.is_same_person ) await this.accept( one , one.to );
		} catch ( error ) {
			await Transport.send( "mirrors.end" , { id } ).catch( ( error ) => console.error( error ) );
			throw error;
		}
		return to.is_same_person;
	},

	// accept says yes for one side, once the person knows who the other one is and where the host can
	// read the docs.
	async accept( { id , text , from , to } , { id: me } ) {
		await Owner.open();
		const isFrom = me === from.id;
		const agreed = this.read( text );
		const page = await Page.openAccount( me );
		if ( isFrom || agreed.two_way ) {
			const [ here , there ] = isFrom ? [ agreed.from_opens , agreed.to_opens ] : [ agreed.to_opens , agreed.from_opens ];
			await Copies.tellReads( { reads: there.filter( ( name ) => !here.includes( name ) ) } );
		}
		await Copies.trust( page , isFrom ? to : from );
		const group = !isFrom && agreed.what.kind === "group" ? await Copies.group( page , id , agreed.name || Text.get( "history.something" ) ) : undefined;
		const { newest , all } = await Keys.of( me );
		const signature = await Crypt.sign( all.get( newest ).signer , "mirror.agree" , [ id , from.id , to.id , text ] );
		await Transport.send( "mirrors.accept" , { id , account: me , group , key_number: newest , signature: Crypt.base64( signature ) } );
		this.watch();
	},

	// read takes the text that both say yes to.
	read( text ) {
		const agreed = JSON.parse( text );
		const what = JSON.parse( agreed.what );
		if ( ![ "all" , "collection" , "group" , "doc" ].includes( what.kind ) ) throw new CannotOpen();
		return { ...agreed , what };
	},

	// Taking turns.

	// watch goes on with the mirrors for as long as there are any and the shell is open.
	async watch() {
		if ( this.isWatching || Shell.main ) return;
		this.isWatching = true;
		try {
			for ( ; ; ) {
				let hasAny = true;
				try { hasAny = await this.keepUp(); } catch ( error ) { console.error( error ); }
				if ( !hasAny ) return;
				await new Promise( ( resolve ) => { setTimeout( resolve , ( document.hidden ? this.HIDDEN : this.EVERY ) * ( 0.75 + Math.random() / 2 ) ); } );
			}
		} finally {
			this.isWatching = false;
		}
	},

	// keepUp does all that waits for this person's browsers, in one tab, and says whether there is a
	// mirror at all.
	async keepUp() {
		if ( Shell.main || !Owner.isOpen ) return false;
		return navigator.locks.request( "lambda-mirrors" , { ifAvailable: true } , async ( lock ) => {
			if ( !lock ) return true;
			for ( let left = this.ROUNDS; left > 0; left-- ) {
				const { items , has_any } = await Transport.send( "mirrors.due" );
				let done = 0;
				for ( const one of items ) {
					try { done += await this.go( one ); } catch ( error ) { console.error( error ); }
				}
				if ( done === 0 ) return has_any;
			}
			return true;
		});
	},

	// go takes the turns of one side of a mirror, and gives how many there were.
	async go( one ) {
		const context = await this.open( one );
		if ( !context ) return 0;
		let done = 0;
		for ( const doc of one.docs ) {
			try { if ( await this.turn( context , doc ) ) done++; } catch ( error ) {
				// Somebody changed it since. It comes again.
				if ( error.code !== "changed" ) console.error( error );
			}
		}
		return done;
	},

	// open checks that both said yes to exactly this, and who the other one is.
	async open( { id , side , two_way , text , ends , docs } ) {
		const [ me , other ] = [ ends[ side ].account , ends[ 1 - side ].account ];
		const page = await Page.openAccount( me );
		const { ask , lists } = await Sharing.open( page );
		const numbers = docs.map( ( { theirs } ) => theirs?.key_number ).filter( Boolean );
		const wants = new Map( [ [ me , [ ends[ side ].key_number ] ] , [ other , [ ends[ 1 - side ].key_number , ...numbers ] ] ] );
		const found = await Trust.of( me , ask , [ me , other ] , wants );
		const to = found.get( other );
		// Nobody is asked anything in the background. It waits until the person has said who it is.
		if ( [ "changed" , "new" , "none" ].includes( to.state ) ) return null;
		for ( const { account , key_number , signature } of ends ) {
			const sign = found.get( account ).keys.get( key_number )?.sign;
			const isRight = sign && signature && await Crypt.check( Crypt.fromBase64( sign ) , "mirror.agree" , [ id , ends[ 0 ].account , ends[ 1 ].account , text ] , Crypt.fromBase64( signature ) );
			if ( !isRight ) throw new CannotOpen();
		}
		const agreed = this.read( text );
		if ( agreed.two_way !== two_way ) throw new CannotOpen();
		const keys = await Keys.of( me );
		// Where the host can read what the other side has.
		const opens = side === 0 ? agreed.to_opens : agreed.from_opens;
		return { id , side , page , me , other , to , two_way , agreed , keys , lists , opens };
	},

	// turn takes the next turn with one doc. It says whether that changed anything.
	async turn( context , doc ) {
		const missing = new Set();
		for ( let left = this.TRIES; left > 0 && doc; left-- ) {
			const collection = context.page.collections.find( ( { id } ) => id === doc.own_collection );
			if ( !collection ) return false;
			const own = doc.own && this.openState( context , doc );
			const theirs = doc.theirs && await this.openSaid( context , collection , doc );
			const now = doc.now && await this.now( context , collection , doc , [ theirs , own ] );
			await this.checkPlace( context , collection , doc , now );
			const turn = doc.is_copy ? Turns.ofCopy( now , own , theirs , !context.two_way ) : Turns.ofOriginal( now , own , theirs , !context.two_way );
			if ( !turn ) {
				if ( !now || !own || doc.own.is_as_it_was ) return false;
				// It was changed and changed back.
				await this.save( context , collection , doc , now , { word: own , stays: true , isSaid: true } );
				return true;
			}
			const files = turn.stays || !turn.word.data ? null : this.filesOf( context , doc , now , turn.word , missing );
			if ( !files?.hasWork ) {
				await this.save( context , collection , doc , now , turn );
				return true;
			}
			if ( !now?.data ) {
				// The files need the doc. Until they are there it has said nothing new, so a break here never
				// looks as if somebody had deleted them.
				const word = { ...turn.word , files: {} , lost: null , number: own?.number ?? 0 , is_same: false };
				await this.save( context , collection , doc , now , { word , stays: false , isSaid: true } );
			} else if ( doc.is_copy && !context.two_way && Files.isOld( now.place ) ) {
				// Nobody else can give it a new key.
				await this.save( context , collection , doc , now , { word: { ...own , data: now.data } , stays: false , isSaid: true } );
			} else {
				await this.bring( context , now , files , missing );
			}
			const { items } = await Transport.send( "mirrors.due" , { id: context.id , doc: doc.doc } );
			doc = items.find( ( one ) => one.id === context.id && one.side === context.side )?.docs[ 0 ];
		}
		return true;
	},

	// checkPlace fails if the host names a doc that is not in the mirror. What this account said of it
	// before is sealed with its own key, so that is enough.
	async checkPlace( context , collection , doc , now ) {
		const { id , side , agreed: { what , collection: name } , me , lists } = context;
		const wrong = () => { throw new CannotOpen(); };
		if ( doc.is_copy ) {
			if ( doc.uuid !== Crypt.listFor( "mirror.copy" , [ id , doc.doc ] ) ) wrong();
		} else if ( doc.uuid !== doc.doc ) wrong();
		if ( !now?.data || doc.is_copy || doc.own && !doc.own.text.startsWith( "{" ) ) return;
		const { item } = now;
		const isMine = item.owner === me;
		const isGroup = ( group ) => side === 0 ? group === what.group : this.groupsOf( lists , me , id ).includes( group );
		const isIn = {
			all: () => isMine,
			collection: () => isMine && collection.name === name && ( side === 1 || collection.id === what.collection ),
			group: () => isGroup( item.list?.id ),
			doc: () => isMine && side === 0 && item.uuid === what.doc && collection.id === what.collection,
		};
		if ( !isIn[ what.kind ]() ) wrong();
	},

	// groupsOf gives the group that Copies.group made here, for each key that the account had.
	groupsOf( lists , me , id ) {
		return [ ...lists.keys.all.values() ].map( ( { own } ) => Crypt.listFor( "list.shared" , [ me , id , id ] , Crypt.base64( Crypt.subkey( own , "account.lists" ) ) ) );
	},

	// openState opens what this side kept of its last turn.
	openState( { id , keys } , { doc , own } ) {
		// The host could read the doc then.
		if ( own.text.startsWith( "{" ) ) return { ...Turns.read( own.text ) , number: own.number , at: own.at , is_same: own.is_same };
		const [ number , sealed ] = own.text.split( "." );
		const key = Crypt.subkey( keys.all.get( Number( number ) ).own , "mirror.state" , id );
		const text = new TextDecoder( "utf-8" , { fatal: true } ).decode( Crypt.open( key , "mirror.state" , [ id , doc ] , Crypt.fromBase64( sealed ) ) );
		const state = this.openWord( text );
		if ( state.number !== own.number ) throw new CannotOpen();
		return state;
	},

	openWord( text ) {
		const { number , at , is_same } = JSON.parse( text );
		return { ...Turns.read( text ) , number , at , is_same };
	},

	writeWord( { data , files , delete_at , lost , number , at , is_same } ) {
		return JSON.stringify( { data , files , delete_at , lost , number , at , is_same } );
	},

	// openSaid opens what the other side said, if that is really from there.
	async openSaid( { id , me , to , keys , opens } , collection , { doc , theirs } ) {
		const { text , is_sealed , number , at , is_same , key_number , signature } = theirs;
		if ( !is_sealed ) {
			// Only where both know that the host reads it anyway.
			if ( !opens.includes( collection.name ) ) throw new CannotOpen();
			return { ...Turns.read( text ) , number , at , is_same };
		}
		const sign = to.keys.get( key_number )?.sign;
		if ( !sign || !await Crypt.check( Crypt.fromBase64( sign ) , "mirror.change" , [ id , doc , number , me , Crypt.hash( null , Crypt.utf8( text ) ) ] , Crypt.fromBase64( signature ) ) ) throw new CannotOpen();
		for ( const key of [ ...keys.all.values() ].reverse() ) {
			let opened;
			try { opened = Crypt.openBox( Keys.boxOf( key ) , "mirror.said" , [ id , doc , number , me ] , Crypt.fromBase64( text ) ); } catch { continue; }
			const word = this.openWord( new TextDecoder( "utf-8" , { fatal: true } ).decode( opened ) );
			if ( word.number !== number ) throw new CannotOpen();
			return word;
		}
		throw new CannotOpen();
	},

	// keyOn gives the key that a file has on a side. What was not attached there has one that follows
	// from the other.
	keyOn( { id } , entry , isCopy ) {
		const key = Crypt.fromBase64( entry.key );
		return entry.is_of_copy === isCopy ? key : Copies.keyOf( key , id );
	},

	isSameInfo( one , other ) {
		return Fields.plain( Fields.read( one ) ) === Fields.plain( Fields.read( other ) );
	},

	// now gives the doc as this side has it, in the IDs of the side that it is from.
	async now( context , collection , { uuid , is_copy , own , now } , words ) {
		const { page } = context;
		// What only a mirror did is as old as what it brought. Nothing says when a file came, but it was
		// after the last turn.
		const at = own?.is_as_it_was ? own.at : own?.revision === now.revision ? new Date().toISOString() : now.changed_at;
		const is_gone = own?.is_gone === true;
		if ( now.is_gone ) return { data: null , files: {} , delete_at: null , at , is_gone , live: new Map() };
		const place = await Files.place( page , { collection: collection.name , doc: now.id } , true );
		const copy = Docs.copy( page , collection );
		const found = copy.find( now.id );
		if ( found?.item.uuid !== uuid || found.item.revision !== now.revision ) throw Docs.failure( 412 , "changed" , "The doc changed since it was read." );
		// What is known of each file here, by its ID here.
		const entries = new Map();
		for ( const word of words.filter( Boolean ) ) {
			for ( const [ name , entry ] of Object.entries( word.files ) ) entries.set( Crypt.fileId( this.keyOn( context , entry , is_copy ) ) , { name , entry } );
		}
		const live = new Map();
		const { items } = await Files.listOf( page , place , false );
		for ( const { item , key , info } of await Files.openAll( page , place , items ) ) {
			const text = JSON.stringify( info );
			const known = entries.get( item.id );
			const entry = known?.entry ?? { is_of_copy: is_copy , id: item.id , key: Crypt.base64( key ) , size: item.size , piece: item.piece , info: text };
			live.set( item.id , { name: known?.name ?? Crypt.fileId( this.keyOn( context , entry , false ) ) , entry: this.isSameInfo( entry.info , text ) ? entry : { ...entry , info: text } , key } );
		}
		const all = [ ...live.values() ];
		const data = copy.dataOf( found );
		return {
			data: is_copy ? await this.relink( context , data , new Map( [ ...live ].map( ( [ id , { name } ] ) => [ id , name ] ) ) , false ) : data,
			files: Object.fromEntries( all.map( ( { name , entry } ) => [ name , entry ] ) ),
			delete_at: found.item.delete_at ?? null,
			at , is_gone , live , place , item: found.item,
		};
	},

	// relink puts the IDs of the other side where a field holds exactly one. With `back` they are those of
	// this side. `known` are those of the files.
	async relink( { id , me } , data , known , back ) {
		const ids = new Set();
		const look = ( value ) => {
			if ( typeof value === "string" ) {
				if ( ListText.isId( value ) && !known.has( value ) ) ids.add( value );
			} else if ( Array.isArray( value ) ) value.forEach( look );
			else if ( Fields.isObject( value ) && !JSON.isRawJSON( value ) ) Object.values( value ).forEach( look );
		};
		look( data );
		const all = new Map( known );
		const asked = [ ...ids ];
		for ( let at = 0; at < asked.length; at += this.IDS ) {
			const found = await Transport.send( "mirrors.ids" , { id , account: me , ids: asked.slice( at , at + this.IDS ) , back } );
			for ( const [ one , there ] of found.ids ) all.set( one , there );
		}
		return Copies.relink( data , all );
	},

	// filesOf says what has to happen here to the files of a doc.
	filesOf( context , { is_copy } , now , word , missing ) {
		const wanted = new Map();
		for ( const entry of Object.values( word.files ) ) {
			const key = this.keyOn( context , entry , is_copy );
			wanted.set( Crypt.fileId( key ) , { entry , key } );
		}
		const live = now?.live ?? new Map();
		const all = [ ...wanted ];
		const comes = all.filter( ( [ id , { entry } ] ) => !live.has( id ) && !missing.has( id ) && entry.is_of_copy !== is_copy );
		const renamed = all.filter( ( [ id , { entry } ] ) => live.has( id ) && !this.isSameInfo( live.get( id ).entry.info , entry.info ) );
		const goes = [ ...live.keys() ].filter( ( id ) => !wanted.has( id ) );
		return { comes , renamed , goes , hasWork: comes.length + renamed.length + goes.length > 0 };
	},

	async bring( { id: mirror , page , me } , { place } , { comes , renamed , goes } , missing ) {
		const act = { action_id: Transport.newId() };
		const read = async ( file , piece ) => ( await Transport.exchange( "mirrors.file" , { id: mirror , account: me , file , piece } , new Uint8Array() ) ).beside;
		for ( const [ id , { entry , key } ] of comes ) {
			const info = JSON.parse( entry.info );
			try {
				const blob = await Files.whole( page , { item: entry , key: Crypt.fromBase64( entry.key ) , info } , read );
				await Files.bring( page , place , blob , info , { mirror: true } , key , act );
			} catch ( error ) {
				// It is gone over there, and what comes next says so.
				if ( error.code !== "no_file" ) throw error;
				missing.add( id );
			}
		}
		for ( const [ file , { entry , key } ] of renamed ) await Files.ask( page , "files.rename" , { file , info: Files.sealInfo( key , file , JSON.parse( entry.info ) ) , mirror: true } , undefined , act );
		for ( const file of goes ) await Files.ask( page , "files.delete" , { file , mirror: true } , undefined , act );
	},

	// save writes the doc and what this side says of it, both at once. With `isSaid` the other side hears
	// nothing new.
	async save( context , collection , doc , now , { word , first = null , stays , isSaid = false } ) {
		const { id: mirror , page , me , other , to , keys , opens } = context;
		const { newest , all } = keys;
		const act = { action_id: Transport.newId() };
		const copy = Docs.copy( page , collection );
		await copy.open();
		const made = stays ? [] : await this.changes( context , collection , copy , doc , now , word , first , act );
		const kept = Crypt.seal( Crypt.subkey( all.get( newest ).own , "mirror.state" , mirror ) , "mirror.state" , [ mirror , doc.doc ] , Crypt.utf8( this.writeWord( word ) ) );
		const said = {
			id: mirror , doc: doc.doc , collection: doc.collection , is_copy: doc.is_copy,
			seen: doc.theirs?.stamp ?? 0 , revision: doc.now?.revision ?? 0 , files: doc.now?.files ?? "",
			number: word.number , own: `${newest}.${Crypt.base64( kept )}` , at: word.at , stays , is_same: word.is_same,
		};
		if ( !isSaid ) {
			const is_sealed = doc.other_is_sealed;
			// The host could say that it reads the docs there, to get to see them.
			if ( !is_sealed && !opens.includes( collection.name ) ) throw new CannotOpen();
			const box = is_sealed && to.keys.get( to.newest ).box;
			const text = is_sealed ? Crypt.base64( Crypt.sealBox( Crypt.fromBase64( box ) , "mirror.said" , [ mirror , doc.doc , word.number , other ] , Crypt.utf8( this.writeWord( word ) ) ) ) : Turns.write( word );
			const signature = await Crypt.sign( all.get( newest ).signer , "mirror.change" , [ mirror , doc.doc , word.number , other , Crypt.hash( null , Crypt.utf8( text ) ) ] );
			said.sent = { text , is_sealed , key_number: newest , signature: Crypt.base64( signature ) };
		}
		const send = ( made ) => Docs.ask( page , "docs.batch" , { changes: made.map( ( { entry } ) => entry ) , keeps_all: true , mirror: said } , act );
		let sent = made;
		let results;
		try {
			( { results } = await send( made ) );
		} catch ( error ) {
			// Something else here has the ID that somebody chose.
			if ( error.code !== "id_taken" || doc.now || made[ 0 ]?.item.id === doc.uuid ) throw error;
			sent = await this.changes( context , collection , copy , { ...doc , other_id: null } , now , word , first , act );
			( { results } = await send( sent ) );
		}
		for ( const [ at , { item } ] of sent.entries() ) copy.learn( item , results[ at ] );
	},

	// changes gives the sealed states that the doc goes through here, and how each goes to the host.
	async changes( context , collection , copy , doc , now , word , first , act ) {
		const { page } = context;
		const isThere = Boolean( now?.data );
		let before = now?.item ?? null;
		if ( !isThere && doc.now ) {
			if ( !word.data ) return [];
			// It comes back from the trash, and this browser may not know it.
			await Docs.old( page , collection , "docs.trash" , { collection: collection.name , id: doc.now.id } );
			before = copy.docs.get( doc.uuid )?.item;
			if ( before?.revision !== doc.now.revision ) throw Docs.failure( 412 , "changed" , "The doc changed since it was read." );
		}
		const names = new Map( Object.entries( word.files ).map( ( [ name , entry ] ) => [ name , Crypt.fileId( this.keyOn( context , entry , doc.is_copy ) ) ] ) );
		const here = ( data ) => doc.is_copy ? this.relink( context , data , names , true ) : data;
		const isChosen = doc.other_id !== null && Copies.isChosen( doc.other_id );
		const id = before?.id ?? ( isChosen ? doc.other_id : doc.uuid );
		let old = isThere ? copy.dataOf( copy.docs.get( doc.uuid ) ) : {};
		const made = [];
		const add = async ( data , changes , more = {} ) => {
			const isDeleted = data === null;
			const about = Docs.about( collection , changes , isDeleted ? old : data );
			const list = before ? undefined : doc.list;
			const { item , note } = await copy.seal( before , id , data ?? {} , isDeleted , act , about , list , null , doc.uuid );
			const ends = more.delete_at === undefined ? before?.delete_at : more.delete_at;
			before = { ...item , ...ends && { delete_at: ends } };
			old = data ?? old;
			made.push( { item: before , entry: Docs.entryOf( collection , item , { ...note , ...more } ) } );
		};
		const changed = ( data ) => Back.changesOf( "docs.replace" , {} , old , data );
		if ( !word.data ) {
			await add( null , [ { kind: "deleted" } ] );
			return made;
		}
		if ( first && isThere ) {
			const data = await here( first );
			await add( data , changed( data ) );
		}
		const data = await here( word.data );
		const isOver = word.delete_at && Date.parse( word.delete_at ) <= Date.now();
		const more = { ...!isOver && ( before?.delete_at ?? null ) !== word.delete_at && { delete_at: word.delete_at } };
		if ( isThere ) await add( data , changed( data ) , more );
		else if ( before ) await add( data , [ { kind: "restored" } ] , { ...more , restore: true } );
		else await add( data , [ { kind: "made" } ] , more );
		return made;
	},
};
