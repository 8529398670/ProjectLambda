// Exports: a sealed one that the host makes, and one that anything can open, which only this
// browser makes, because the host cannot read everything.
const Exports = {
	// How often the host is asked how far it is, in milliseconds.
	WAIT: 1000,
	SHORTEST: 12,
	// What a readable one says first about itself.
	KIND: "projectlambda-readable",

	start() {
		const button = document.getElementById( "bar-export" );
		button.addEventListener( "click" , () => { if ( Page.current ) Screen.busy( button , () => this.ofPage( Page.current ) ); } );
	},

	// card is what the Apps screen shows of exports and imports.
	async card( apps , instances ) {
		const list = Build.make( "div" , "" );
		await this.fill( list );
		const add = Build.button( Text.get( "moving.export" ) , () => Manage.enter( () => this.form( apps , instances ) ) );
		const take = Build.button( Text.get( "moving.import" ) , () => Manage.enter( () => Imports.begin( apps ) ) );
		return Build.card( Text.get( "moving.heading" ) , Build.line( Text.get( "moving.body" ) , "" ) , list , Build.buttons( apps.length > 0 && add , take ) );
	},

	// fill lists them, and again until the host is done with all of them. With `isMine` they are only those
	// with the docs of one person that this one asked for.
	async fill( list , isMine = false ) {
		const [ made , taken ] = await Promise.all( isMine ? [ Transport.send( "exports.mine" ) , { items: [] } ] : [ "exports.all" , "imports.all" ].map( ( verb ) => Transport.send( verb ) ) );
		const rows = [ ...made.items.map( ( one ) => this.row( one , list , isMine ) ) , ...taken.items.map( ( one ) => Imports.row( one ) ) ];
		list.replaceChildren( ...rows.length > 0 ? [ Build.make( "div" , "shell-rows mt-3" , ...rows ) ] : [] );
		if ( made.items.some( ( { path , problem } ) => !path && !problem ) ) this.later( list , () => this.fill( list , isMine ) );
	},

	// later does something in a while, if the screen still shows what it is for.
	later( shown , work ) {
		setTimeout( () => {
			if ( shown.isConnected ) work().catch( ( error ) => Screen.explain( error ) );
		} , this.WAIT );
	},

	row( { id , name , at , until , size , path , problem } , list , isMine ) {
		const link = path && Build.make( "a" , "btn btn-outline-primary btn-sm" , Text.get( "moving.download" ) );
		if ( link ) {
			Object.assign( link , { href: path , download: "" } );
			// It is a file and no screen of the shell.
			link.addEventListener( "click" , ( event ) => event.stopPropagation() );
		}
		const remove = Devices.button( "devices.remove" , async () => {
			await Transport.send( "exports.remove" , { id } );
			await this.fill( list );
		});
		const said = path ? Text.get( "moving.made" , { bytes: Build.bytes( size ) , until: Build.time( until ) } ) : !problem && Text.get( "moving.making" );
		return Build.row( { icon: "box-arrow-up" , name: Text.get( "moving.export_of" , { name } ) , details: [ Build.time( at ) , said ] , problem: problem && Build.sentence( problem ) , buttons: [ link , !isMine && ( path || problem ) && remove ] } );
	},

	async form( apps , instances ) {
		const accounts = ( await Transport.send( "accounts.list" ) ).items;
		const app = Build.select( apps.map( ( { slug , name } ) => [ slug , name ] ) , apps[ 0 ].slug );
		// Whose data it is, if there is more than one.
		const instance = Build.select( [] );
		const account = Build.select( [] );
		const fields = [ Build.field( Text.get( "instances.one" ) , instance ) , Build.field( Text.get( "switch.heading" ) , account ) ];
		const offer = ( select , field , options ) => {
			select.replaceChildren( ...options.map( ( [ value , text ] ) => new Option( text , value ) ) );
			field.hidden = options.length < 2;
		};
		const offerAccounts = () => offer( account , fields[ 1 ] , accounts.filter( ( one ) => one.instance.id === instance.value ).map( ( { id , name } ) => [ id , name ] ) );
		const offerInstances = () => {
			const own = apps.find( ( { slug } ) => slug === app.value ).instances;
			offer( instance , fields[ 0 ] , instances.filter( ( { id } ) => own.includes( id ) ).map( ( { id , name } ) => [ id , name ] ) );
			offerAccounts();
		};
		app.addEventListener( "change" , offerInstances );
		instance.addEventListener( "change" , offerAccounts );
		offerInstances();
		const where = () => ( { instance: instance.value || undefined } );
		return [
			Text.get( "moving.export" ),
			Build.card( "" , Build.field( Text.get( "moving.app" ) , app ) , fields[ 0 ] ),
			this.sealed( app , where ),
			this.readable( app , apps , () => ( { ...where() , account: account.value || undefined } ) , fields[ 1 ] ),
		];
	},

	sealed( app , where ) {
		const form = this.phrases( async ( passphrase ) => {
			await Transport.send( "exports.make" , { app: app.value , ...where() , passphrase } );
			Manage.leave( Text.get( "moving.making" ) );
		});
		return Build.card( Text.get( "moving.sealed" ) , Build.line( Text.get( "moving.sealed_help" ) , "mb-3" ) , form );
	},

	// person makes a file with the docs of one of these accounts, for another host.
	async person( accounts ) {
		const list = Build.make( "div" , "" );
		await this.fill( list , true );
		const account = Build.select( accounts.map( ( { id , name , instance } ) => [ id , instance ? `${name} · ${instance.name}` : name ] ) , accounts[ 0 ].id );
		const form = this.phrases( async ( passphrase ) => {
			await Transport.send( "exports.person" , { account: account.value , passphrase } );
			form.reset();
			await this.fill( list , true );
		});
		return Build.card( Text.get( "moving.person" ) , Build.line( Text.get( "moving.person_help" ) , "mb-3" ) , accounts.length > 1 && Build.field( Text.get( "switch.heading" ) , account ) , form , list );
	},

	// phrases asks twice for a new passphrase.
	phrases( work ) {
		const [ phrase , again ] = [ Build.input( "" , "password" ) , Build.input( "" , "password" ) ];
		for ( const input of [ phrase , again ] ) Object.assign( input , { required: true , autocomplete: "new-password" } );
		phrase.minLength = this.SHORTEST;
		again.addEventListener( "input" , () => again.setCustomValidity( "" ) );
		const button = Build.make( "button" , "btn btn-primary" , Text.get( "moving.make" ) );
		const form = Build.make( "form" , "" , Build.field( Text.get( "moving.passphrase" ) , phrase , Text.get( "moving.passphrase_help" ) ) , Build.field( Text.get( "moving.again" ) , again ) , button );
		form.addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			if ( phrase.value !== again.value ) {
				again.setCustomValidity( Text.get( "moving.not_same" ) );
				again.reportValidity();
				return;
			}
			Screen.busy( button , () => work( phrase.value ) );
		});
		return form;
	},

	readable( app , apps , where , choice ) {
		const [ said , buttons ] = [ Build.line( "" , "mt-2" ) , Build.buttons() ];
		said.setAttribute( "role" , "status" );
		const make = Build.button( Text.get( "moving.make" ) , async () => {
			const { name , slug } = apps.find( ( { slug } ) => slug === app.value );
			const file = new File( [ await this.packApp( slug , where() , ( done , all ) => { said.textContent = Text.get( "moving.progress" , { done , all } ); } ) ] , `${slug}-${new Date().toISOString().slice( 0 , 10 )}.zip` , { type: "application/zip" } );
			said.textContent = Text.get( "moving.ready" , { name , bytes: Build.bytes( file.size ) } );
			buttons.replaceChildren( make , Build.button( Text.get( "moving.save" ) , () => Dialogs.give( file ) , "btn-primary" ) );
		});
		buttons.append( make );
		return Build.card( Text.get( "moving.readable" ) , Build.line( Text.get( "moving.readable_help" ) , "mb-3" ) , choice , said , buttons );
	},

	json( value ) {
		return new Blob( [ JSON.stringify( value , null , 2 ) + "\n" ] );
	},

	// packApp opens everything of an app for the owner and gives the zip file.
	async packApp( slug , where , tell ) {
		await Owner.open();
		const page = await Page.openData( { app: slug , ...where } );
		return this.pack( page , tell , { settings: page.settings , code: ( await this.setup( page ) ).code } );
	},

	// ofPage makes one of the app that is open: with the docs of whoever asks, and for who runs the
	// instance with every doc that they can open, the settings and the code.
	async ofPage( page ) {
		const { name , slug } = page.app;
		// The setup is only given at the address of the host.
		const isRunning = Shell.main === "" && PeopleList.isAtLeast( page.me.role , "instance-admin" );
		const said = Text.get( isRunning ? "moving.my_app_help" : "moving.my_docs_help" , { app: name } );
		if ( !await Ask.show( Text.get( "moving.my_docs" ) , said , Text.get( "moving.make" ) , Text.get( "ask.no" ) ) ) return;
		const own = await Page.openApart( page.start , page.me.id );
		if ( own.address ) throw new HostError( 400 , { code: "not_possible" , message: "The app has an address of its own." , source: "browser" } );
		const zip = await this.pack( own , () => {} , isRunning ? await this.setup( own ) : { isOwn: true } );
		const file = new File( [ zip ] , `${slug}-${new Date().toISOString().slice( 0 , 10 )}.zip` , { type: "application/zip" } );
		if ( await Ask.show( Text.get( "moving.my_docs" ) , Text.get( "moving.ready" , { name , bytes: Build.bytes( file.size ) } ) , Text.get( "moving.save" ) , Text.get( "ask.no" ) ) ) await Dialogs.give( file );
	},

	// pack gives the zip file of what a page has. With `isOwn` it has only the docs that are its
	// account's.
	async pack( page , tell , { settings , code = [] , isOwn = false } ) {
		const files = [];
		const all = [];
		for ( const collection of page.collections ) for ( const doc of await Docs.allOf( page , collection , null ) ) if ( !isOwn || doc.item.owner === page.me.id ) all.push( [ collection , doc ] );
		let done = 0;
		tell( done , all.length );
		await Files.each( all , async ( [ collection , doc ] ) => {
			files.push( ...await this.packDoc( page , collection , doc ) );
			tell( ++done , all.length );
		});
		files.sort( ( one , other ) => Fields.compareTexts( one.path , other.path ) );
		const about = {
			kind: this.KIND,
			id: Transport.newId(),
			made_at: new Date().toISOString(),
			app: page.app,
			instance: page.instance.name,
			collections: page.collections.map( ( { name , new_docs } ) => ( { name , new_docs } ) ),
			...await Placing.outline( page , [ ...new Set( all.map( ( [ , { item } ] ) => item.list?.id ).filter( Boolean ) ) ] ),
			left_out: [ ...settings === undefined ? [ "settings" , "code" ] : [] , "secrets" , "old copies" , "the trash" , "what can be undone" , "small copies of files" ],
		};
		return Zip.make( [
			{ path: `about.json` , blob: this.json( about ) },
			...settings === undefined ? [] : [ { path: `config.yaml` , blob: new Blob( [ settings ] ) } ],
			...code,
			...files,
		]);
	},

	async packDoc( page , collection , doc ) {
		const copy = Docs.copy( page , collection );
		const { id , created_at , changed_at , delete_at } = doc.item;
		const place = { collection , id , copy , item: doc.item.sealed ? doc.item : null };
		const { items } = await Files.listOf( page , place , false );
		const packed = [];
		const files = [];
		for ( const file of await Files.openAll( page , place , items ) ) {
			const { item , key , info } = file;
			const path = `files/${collection.name}/${id}/${item.id.slice( 0 , 8 )}/${info.name}`;
			packed.push( { path , blob: await Files.whole( page , file ) } );
			// With its key it has the same ID again wherever it goes.
			files.push( { id: item.id , key: Crypt.base64( key ) , name: info.name , type: info.type , path } );
		}
		packed.push( { path: `docs/${collection.name}/${id}.json` , blob: this.json( { id , created_at , changed_at , delete_at , list: doc.item.list?.id , data: copy.dataOf( doc ) , files } ) } );
		return packed;
	},

	// setup gives the settings and the files of the code of an app.
	async setup( { app: { slug: app } , instance: { id: instance } } ) {
		const { items , settings } = await Transport.send( "exports.code" , { app , instance } );
		const files = [];
		for ( const { piece , path } of items ) {
			const { beside } = await Transport.exchange( "exports.code" , { app , instance , piece , path } , new Uint8Array() );
			files.push( { path: `code/${piece}/${path}` , blob: new Blob( [ beside ] ) } );
		}
		return { settings , code: files };
	},
};
