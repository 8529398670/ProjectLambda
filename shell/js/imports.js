// Imports: the file goes to the host in parts, which opens it and takes in what nothing is in the
// way of. The rest is saved from here, because only this browser can open and sign it.
const Imports = {
	// How much of the file goes at once, in bytes.
	PART: 4 * 1024 * 1024,
	// How many docs are saved between two notes of how far it is.
	SOME: 100,
	CHOICES: [ "here" , "file" , "both" ],
	// The import that somebody just said yes to here, by its ID.
	taking: "",

	row( one ) {
		const said = {
			arriving: one.arrived < one.size ? Text.get( "moving.arrived" , { arrived: Build.bytes( one.arrived ) , size: Build.bytes( one.size ) } ) : Text.get( "moving.not_open" ),
			opening: Text.get( "moving.opening" ),
			ready: Text.get( "moving.not_taken" ),
			taking: Text.get( "moving.taking" ),
			taken: Text.get( "moving.taken" , { count: one.added } ),
			undone: Text.get( "moving.undone" ),
		}[ one.state ];
		return Build.row( { icon: "box-arrow-in-down" , name: Text.get( "moving.import_of" , { name: one.name } ) , details: [ Build.time( one.at ) , said ] , problem: one.problem && Build.sentence( one.problem ) , open: () => Manage.enter( () => this.one( one.id ) ) } );
	},

	// begin asks for a file, and goes on with what it is.
	begin( apps ) {
		const box = Build.make( "div" , "" );
		box.append( this.picker( box , ( file ) => this.take( box , file , { apps } ) ) );
		return [ Text.get( "moving.import" ) , box ];
	},

	async one( id ) {
		const box = Build.make( "div" , "" );
		await this.draw( box , id );
		return [ Text.get( "moving.import" ) , box ];
	},

	picker( box , work ) {
		const input = Build.make( "input" , "form-control" );
		input.type = "file";
		input.addEventListener( "change" , () => { if ( input.files[ 0 ] ) Screen.busy( input , () => work( input.files[ 0 ] ) ); } );
		return Build.card( "" , Build.field( Text.get( "moving.file" ) , input , Text.get( "moving.file_help" ) ) );
	},

	// take begins with a file. `work` gives what to show instead of the preview.
	async take( box , file , { apps = null , work = null } ) {
		const start = await Files.bytesOf( file.slice( 0 , 4 ) );
		if ( apps && Zip.reader( start ).next( Math.min( 4 , start.length ) ) === 0x04034b50 ) return Readable.draw( box , file , apps );
		// One that a break stopped goes on.
		const { items } = await Transport.send( "imports.all" );
		const begun = items.find( ( one ) => one.state === "arriving" && one.name === file.name && one.size === file.size );
		const { id } = begun ?? await Transport.send( "imports.begin" , { name: file.name , size: file.size } );
		await this.send( box , id , file , begun?.arrived ?? 0 );
		await this.draw( box , id , work );
	},

	// send sends what the host does not have yet.
	async send( box , id , file , arrived ) {
		const said = Build.line( "" , "" );
		said.setAttribute( "role" , "status" );
		box.replaceChildren( Build.card( "" , said ) );
		const tell = () => { said.textContent = Text.get( "moving.arrived" , { arrived: Build.bytes( arrived ) , size: Build.bytes( file.size ) } ); };
		tell();
		const isShown = () => box.isConnected;
		for ( let end = Date.now() + Files.TRY_FOR , tried = 0; arrived < file.size; ) {
			// Whoever left can go on with it later.
			if ( !isShown() ) return;
			try {
				const { result } = await Transport.exchange( "imports.send" , { id , at: arrived } , await Files.bytesOf( file.slice( arrived , arrived + this.PART ) ) );
				arrived = result.arrived;
				[ end , tried ] = [ Date.now() + Files.TRY_FOR , 0 ];
				tell();
			} catch ( error ) {
				if ( !( error instanceof HostError ) || Date.now() > end || !Files.isPassing( { status: error.status , error } , tried++ ) ) throw error;
				await new Promise( ( resolve ) => { setTimeout( resolve , Math.min( Files.WAIT * 2 ** tried , Files.LONGEST_WAIT ) ); } );
			}
		}
	},

	// draw shows how far one is. While the host works on it, that is asked again and again.
	async draw( box , id , work = null , account = undefined ) {
		const one = await Transport.send( "imports.show" , { id , account } );
		const again = () => this.draw( box , id , work );
		if ( one.state === "opening" || one.state === "taking" ) Exports.later( box , again );
		const shown = await {
			arriving: () => one.arrived < one.size ? [ this.picker( box , ( file ) => this.goOn( box , one , file , work ) ) ] : [ this.phrase( one , again ) ],
			opening: () => [ Build.card( "" , Build.line( Text.get( "moving.opening" ) , "" ) ) ],
			ready: () => work ? work( one ) : this.preview( one , again , ( account ) => this.draw( box , id , work , account ) ),
			taking: () => [ Build.card( "" , Build.line( Text.get( "moving.taking" ) , "" ) ) ],
			taken: () => this.rest( one , again ),
			undone: () => this.preview( one , again , ( account ) => this.draw( box , id , work , account ) ),
		}[ one.state ]();
		const problem = one.problem && Build.make( "p" , "alert alert-warning" , Build.sentence( one.problem ) );
		const remove = !work && ![ "opening" , "taking" ].includes( one.state ) && Build.buttons( Devices.button( "moving.forget" , async () => {
			await Transport.send( "imports.remove" , { id } );
			Manage.leave( "" );
		}));
		box.replaceChildren( ...[ problem , ...shown , remove ].filter( Boolean ) );
	},

	async goOn( box , one , file , work ) {
		if ( file.name !== one.name || file.size !== one.size ) throw new HostError( 400 , { code: "other_file" , message: Text.get( "moving.other_file" , { name: one.name } ) , source: "browser" } );
		await this.send( box , one.id , file , one.arrived );
		await this.draw( box , one.id , work );
	},

	phrase( { id } , again ) {
		const phrase = Build.input( "" , "password" );
		phrase.required = true;
		const button = Build.make( "button" , "btn btn-primary" , Text.get( "moving.open" ) );
		const form = Build.make( "form" , "" , Build.field( Text.get( "moving.passphrase" ) , phrase ) , button );
		form.addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			Screen.busy( button , async () => {
				await Transport.send( "imports.open" , { id , passphrase: phrase.value } );
				await again();
			});
		});
		return Build.card( "" , form );
	},

	about( { app , account , from , made_at } ) {
		return Build.line( Text.get( "moving.about" , { name: app?.name ?? account?.name ?? Text.get( "moving.docs" ) , from , time: Build.time( made_at ) } ) , "mb-3" );
	},

	collections( collections ) {
		return Build.rows( collections.map( ( one ) => Build.row( {
			icon: "collection" , name: one.name,
			details: [
				one.is_new && Text.get( "moving.is_new" ),
				...[ "new" , "same" , "waiting" , "clashes" ].map( ( name ) => one[ name ] > 0 && Text.get( `moving.count_${name}` , { count: one[ name ] } ) ),
			],
			problem: one.is_blocked ? Text.get( "moving.is_blocked" ) : one.closed > 0 && Text.get( "moving.count_closed" , { count: one.closed } ),
		})) , Text.get( "moving.no_docs" ) );
	},

	// preview shows what would come in. Nothing is saved before the button. `choose` draws it for another
	// account.
	preview( one , again , choose ) {
		const { id , app , secrets , collections } = one;
		const parts = [ this.about( one ) , this.collections( collections ) ];
		const input = { id , app: "skip" , account: one.into };
		if ( one.into ) {
			const into = Build.select( one.places.map( ( { id , name , instance } ) => [ id , `${name} · ${instance.name}` ] ) , one.into );
			into.addEventListener( "change" , () => Screen.busy( into , () => choose( into.value ) ) );
			parts.splice( 1 , 0 , Build.field( Text.get( "moving.gets" ) , into , Text.get( "moving.gets_help" ) ) );
		}
		if ( app ) {
			const choices = app.is_here ? [ "skip" , "replace" , "add" ] : [ "add" , "skip" ];
			const choice = Build.select( choices.map( ( name ) => [ name , Text.get( `moving.app_${name}` , { slug: app.slug } ) ] ) , choices[ 0 ] );
			const slug = Build.input( app.is_here ? `${app.slug}-2` : app.slug );
			const field = Build.field( Text.get( "apps.slug" ) , slug );
			const change = () => {
				field.hidden = choice.value !== "add";
				input.app = choice.value;
				if ( choice.value === "add" ) input.slug = slug.value; else delete input.slug;
			};
			for ( const [ control , kind ] of [ [ choice , "change" ] , [ slug , "input" ] ] ) control.addEventListener( kind , change );
			change();
			parts.push( Build.make( "div" , "mt-3" , Build.field( Text.get( "moving.app_choice" , { name: app.name } ) , choice ) , field ) );
			if ( app.missing.length > 0 ) parts.push( Build.line( Text.get( "moving.code" , { names: app.missing.join( ", " ) } ) ) );
			if ( app.problem ) parts.push( Build.make( "p" , "alert alert-warning" , Build.sentence( app.problem ) ) );
		}
		if ( secrets.length > 0 ) parts.push( Build.make( "p" , "alert alert-warning mt-3" , Text.get( "moving.secrets" , { names: secrets.join( ", " ) } ) ) );
		const take = Build.button( Text.get( "moving.take" ) , async () => {
			await Transport.send( "imports.take" , input );
			this.taking = id;
			await again();
		} , "btn-primary" );
		return [ Build.card( Text.get( "moving.preview" ) , ...parts , Build.buttons( take ) ) ];
	},

	// choices asks for each collection with clashes what happens with them.
	choices( clashing ) {
		const chosen = new Map();
		const fields = clashing.map( ( { name , clashes } ) => {
			const select = Build.select( this.CHOICES.map( ( choice ) => [ choice , Text.get( `moving.keep_${choice}` ) ] ) , "here" );
			chosen.set( name , select );
			return Build.field( Text.get( "moving.clashes_in" , { name , count: clashes } ) , select );
		});
		return { fields , of: ( name ) => chosen.get( name )?.value ?? "here" };
	},

	// rest is what this browser still has to do after the host.
	async rest( one , again ) {
		const waiting = one.collections.filter( ( { waiting , clashes } ) => waiting + clashes > 0 );
		const said = Build.line( waiting.length > 0 ? Text.get( "moving.rest" ) : Text.get( "moving.done" ) , "mt-3" );
		said.setAttribute( "role" , "status" );
		const parts = [ this.about( one ) , this.collections( one.collections ) , said ];
		if ( waiting.length === 0 ) return [ Build.card( Text.get( "moving.taken" , { count: one.added } ) , ...parts ) ];
		const choices = this.choices( waiting.filter( ( { clashes } ) => clashes > 0 ) );
		const page = one.people.length > 0 ? await Page.openData( { import: one.id } ) : null;
		const people = await Placing.choices( page , one.people );
		const all = waiting.reduce( ( sum , { waiting , clashes } ) => sum + waiting + clashes , 0 );
		const go = Build.button( Text.get( "moving.go_on" ) , async () => {
			let done = 0;
			await this.finish( one , waiting , choices.of , people.of , () => { said.textContent = Text.get( "moving.progress" , { done: ++done , all } ); } );
			await again();
		} , "btn-primary" );
		// Whoever just pressed Import has nothing more to say, unless something is different here.
		const goesOn = this.taking === one.id && choices.fields.length + people.fields.length === 0;
		this.taking = "";
		if ( goesOn ) setTimeout( () => { if ( go.isConnected ) go.click(); } );
		return [ Build.card( Text.get( "moving.taken" , { count: one.added } ) , ...parts , ...choices.fields , ...people.fields , Build.buttons( go ) ) ];
	},

	async finish( one , waiting , choiceOf , personOf , tell ) {
		await Owner.open();
		const page = await Page.openData( { import: one.id } );
		// All of it is one step.
		const act = { part_of: Transport.newId() };
		for ( const { id: collection , name } of waiting ) {
			const here = page.collections.find( ( { id } ) => id === collection ) ?? page.collections.find( ( one ) => one.name === name );
			const from = new Copy( collection , one.instance , page.me.id );
			// It is not the one that this browser keeps.
			from.loading = Promise.resolve();
			from.ask = ( verb , input ) => Docs.ask( page , verb , input );
			await from.open();
			const isPlain = await Docs.isPlain( page , here );
			let isAsked = isPlain;
			for ( let after; ; ) {
				const { items , lists = [] , ...given } = await Transport.send( "imports.waiting" , { id: one.id , collection , after } );
				if ( items.length === 0 ) break;
				// Nobody signed those, so the host could have written them.
				if ( !isAsked && items.some( ( { doc } ) => !doc.sealed ) ) {
					if ( !await Ask.show( Text.get( "moving.unsigned_heading" ) , Text.get( "moving.unsigned" , { name } ) , Text.get( "moving.take" ) , Text.get( "ask.not_now" ) ) ) return;
					isAsked = true;
				}
				from.lists = await this.listsOf( page , lists );
				const signed = this.signedOf( lists , from.lists , one.instance );
				const proofs = from.proofsOf( given );
				await Files.each( items , async ( item ) => {
					const doc = await this.read( page , one.id , from , item , proofs );
					// The host could leave out that there is another one.
					if ( !isPlain ) doc.is_clash ||= await this.isOther( page , here , doc );
					const list = item.doc.list && await Placing.listFor( page , one.id , item.doc.sealed ? signed : lists , personOf , item.doc.list.id );
					await Arriving.save( page , here.name , { ...doc , list } , choiceOf( name ) , one.id , act );
					tell();
				});
				await Transport.send( "imports.done" , { id: one.id , collection , docs: items.map( ( { doc } ) => doc.uuid ) } );
				after = items.at( -1 ).doc.uuid;
			}
		}
	},

	// isOther says whether there is another doc here with the same ID and something else in it.
	async isOther( page , collection , { id , data } ) {
		await Docs.fetch( page , collection , [ id ] );
		const copy = Docs.copy( page , collection );
		const doc = copy.find( id );
		return doc !== null && ( copy.isBroken( doc ) || Fields.plain( copy.dataOf( doc ) ) !== Fields.plain( data ) );
	},

	// listsOf gives the lists of a file as they were there, apart from those that are here.
	async listsOf( page , outlines ) {
		const there = new SharedLists( page.me.id , true );
		there.keys = await Keys.of( page.me.id );
		const given = new Map( outlines.filter( ( { sealed } ) => sealed ).map( ( { id , sealed } ) => [ id , sealed ] ) );
		const ask = ( verb , input ) => verb === "lists.read" ? { items: input.lists.filter( ( { id } ) => given.has( id ) ).map( ( { id , after } ) => ( { ...given.get( id ) , versions: given.get( id ).versions.slice( after ) } ) ) } : Docs.ask( page , verb , input );
		await there.load( ask , [ ...given.keys() ].map( ( id ) => ( { id , number: 0 } ) ) );
		return there;
	},

	// signedOf says who is on lists as somebody signed it, and not as the host tells it. Nobody signs what
	// a group is called.
	signedOf( outlines , { lists } , instance ) {
		const everyone = ListText.isId( instance ) ? Crypt.listFor( "list.everyone" , [ instance ] ) : null;
		return outlines.flatMap( ( { id , name , sealed } ) => {
			const list = sealed && lists.get( id )?.versions.at( -1 )?.list;
			return list ? [ { id , name , kind: list.kind , members: list.members , is_everyone: id === everyone } ] : [];
		});
	},

	// read checks and opens a doc of an import, and finds its files.
	async read( page , id , from , { doc , files , is_clash } , proofs ) {
		if ( doc.sealed && !await from.isSigned( doc , proofs , true ) ) throw from.bad( doc.id );
		const place = { copy: from , item: doc.sealed ? doc : null };
		const read = async ( file , piece ) => ( await Transport.exchange( "imports.read" , { id , file , piece } , new Uint8Array() ) ).beside;
		const open = ( item ) => {
			const file = Files.open( place , item );
			return { id: item.id , key: file.key , info: file.info , copy: item.copy , blob: () => Files.whole( page , file , read ) };
		};
		const whole = files.filter( ( { copy_of } ) => !copy_of ).map( ( item ) => ( { ...open( item ) , copies: files.filter( ( { copy_of } ) => copy_of === item.id ).map( open ) } ) );
		return { id: doc.id , data: from.read( doc ) , files: whole , delete_at: doc.delete_at , is_clash };
	},
};

// The other kind of export, which comes in as new docs of an app that is here.
const Readable = {
	async draw( box , file , apps ) {
		const files = await Zip.open( file );
		const json = async ( path ) => Fields.read( await ( await files.get( path ).blob() ).text() );
		const about = files.has( `about.json` ) && await json( `about.json` );
		if ( about?.kind !== Exports.KIND || typeof about.id !== "string" ) throw Zip.bad();
		const docs = Map.groupBy( [ ...files.keys() ].filter( ( path ) => /^docs\/[^/]+\/[^/]+\.json$/.test( path ) ) , ( path ) => path.split( "/" )[ 1 ] );
		if ( apps.length === 0 ) throw new HostError( 400 , { code: "no_app" , message: Text.get( "moving.no_app" ) , source: "browser" } );
		const app = Build.select( apps.map( ( { slug , name } ) => [ slug , name ] ) , apps.some( ( { slug } ) => slug === about.app.slug ) ? about.app.slug : apps[ 0 ].slug );
		const shown = Build.make( "div" , "" );
		const look = async () => shown.replaceChildren( ...await this.preview( shown , app.value , about , docs , json , files ) );
		app.addEventListener( "change" , () => Screen.busy( app , look ) );
		await look();
		box.replaceChildren( Build.card( Text.get( "moving.preview" ) , Imports.about( { app: about.app , from: about.instance , made_at: about.made_at } ) , Build.field( Text.get( "moving.into" ) , app , Text.get( "moving.into_help" ) ) , shown ) );
	},

	// preview compares the docs with those that are here.
	async preview( shown , slug , about , docs , json , files ) {
		await Owner.open();
		const page = await Page.openData( { app: slug , write: true } );
		const [ found , wanted ] = [ [] , [] ];
		const { lists = [] , people: named = [] } = about;
		const shared = new Set();
		for ( const [ name , paths ] of docs ) {
			const collection = page.collections.find( ( one ) => one.name === name );
			const one = { name , new: 0 , same: 0 , waiting: 0 , clashes: 0 , closed: collection ? 0 : paths.length };
			found.push( one );
			if ( !collection ) continue;
			const here = new Map( ( await Docs.allOf( page , collection , null ) ).map( ( doc ) => [ doc.item.id , doc ] ) );
			const copy = Docs.copy( page , collection );
			for ( const path of paths ) {
				const doc = await json( path );
				const other = here.get( doc.id );
				const isSame = other !== undefined && Fields.plain( copy.dataOf( other ) ) === Fields.plain( doc.data );
				one[ isSame ? "same" : other ? "clashes" : "new" ]++;
				// One that is the same can still lack some of its files.
				if ( !isSame || doc.files.length > 0 ) wanted.push( { name , path , is_same: isSame , is_clash: other !== undefined && !isSame } );
				if ( !isSame && doc.list ) shared.add( doc.list );
			}
		}
		const choices = Imports.choices( found.filter( ( { clashes } ) => clashes > 0 ) );
		const on = lists.filter( ( { id } ) => shared.has( id ) ).flatMap( ( { members } ) => members );
		const also = lists.filter( ( { id , is_everyone } ) => !is_everyone && ( shared.has( id ) || on.some( ( { group } ) => group === id ) ) ).flatMap( ( { members } ) => members );
		const people = await Placing.choices( page , named.filter( ( { account } ) => also.some( ( one ) => one.account === account ) ) );
		const said = Build.line( "" , "mt-3" );
		said.setAttribute( "role" , "status" );
		const take = Build.button( Text.get( "moving.take" ) , async () => {
			const act = { part_of: Transport.newId() };
			let done = 0;
			await Files.each( wanted , async ( { name , path , ...is } ) => {
				const doc = await json( path );
				const list = doc.list && await Placing.listFor( page , about.id , lists , people.of , doc.list );
				await Arriving.save( page , name , { ...doc , list , files: doc.files.map( ( file ) => this.file( file , files ) ) , ...is } , choices.of( name ) , about.id , act );
				said.textContent = Text.get( "moving.progress" , { done: ++done , all: wanted.length } );
			});
			Manage.leave( Text.get( "moving.done" ) );
		} , "btn-primary" );
		return [ Imports.collections( found ) , said , ...choices.fields , ...people.fields , Build.buttons( take ) ];
	},

	file( { id , key , name , type , path } , files ) {
		const packed = files.get( path );
		if ( !packed ) throw Zip.bad();
		return { id , key: key && Crypt.fromBase64( key ) , info: { name: Files.name( name ) , type: Files.type( { type } ) , size: packed.size } , blob: () => packed.blob() };
	},
};
