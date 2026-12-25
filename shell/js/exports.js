// Exports: a sealed one that the host makes, and one that anything can open, which only this
// browser makes, because the host cannot read everything.
const Exports = {
	// How often the host is asked how far it is, in milliseconds.
	WAIT: 1000,
	SHORTEST: 12,
	// What a readable one says first about itself.
	KIND: "projectlambda-readable",

	// card is what the Apps screen shows of exports and imports.
	async card( apps ) {
		const list = Build.make( "div" , "" );
		await this.fill( list );
		const add = Build.button( Text.get( "moving.export" ) , () => Manage.enter( () => this.form( apps ) ) );
		const take = Build.button( Text.get( "moving.import" ) , () => Manage.enter( () => Imports.begin( apps ) ) );
		return Build.card( Text.get( "moving.heading" ) , Build.line( Text.get( "moving.body" ) , "" ) , list , Build.buttons( apps.length > 0 && add , take ) );
	},

	// fill lists them, and again until the host is done with all of them.
	async fill( list ) {
		const [ made , taken ] = await Promise.all( [ "exports.all" , "imports.all" ].map( ( verb ) => Transport.send( verb ) ) );
		const rows = [ ...made.items.map( ( one ) => this.row( one , list ) ) , ...taken.items.map( ( one ) => Imports.row( one ) ) ];
		list.replaceChildren( ...rows.length > 0 ? [ Build.make( "div" , "shell-rows mt-3" , ...rows ) ] : [] );
		if ( made.items.some( ( { path , problem } ) => !path && !problem ) ) this.later( list , () => this.fill( list ) );
	},

	// later does something in a while, if the screen still shows what it is for.
	later( shown , work ) {
		setTimeout( () => {
			if ( shown.isConnected ) work().catch( ( error ) => Screen.explain( error ) );
		} , this.WAIT );
	},

	row( { id , name , at , until , size , path , problem } , list ) {
		const link = path && Build.make( "a" , "btn btn-outline-primary btn-sm" , Text.get( "moving.download" ) );
		if ( link ) {
			Object.assign( link , { href: path , download: "" } );
			// It is a file and no screen of the shell.
			link.addEventListener( "click" , ( event ) => event.stopPropagation() );
		}
		const remove = Devices.button( "devices.remove" , async () => {
			await Transport.send( "exports.remove" , { id } );
			await this.fill( list );
		} );
		const said = path ? Text.get( "moving.made" , { bytes: Build.bytes( size ) , until: Build.time( until ) } ) : !problem && Text.get( "moving.making" );
		return Build.row( { icon: "box-arrow-up" , name: Text.get( "moving.export_of" , { name } ) , details: [ Build.time( at ) , said ] , problem: problem && Build.sentence( problem ) , buttons: [ link , ( path || problem ) && remove ] } );
	},

	form( apps ) {
		const app = Build.select( apps.map( ( { slug , name } ) => [ slug , name ] ) , apps[ 0 ].slug );
		return [
			Text.get( "moving.export" ),
			Build.card( "" , Build.field( Text.get( "moving.app" ) , app ) ),
			this.sealed( app ),
			this.readable( app , apps ),
		];
	},

	sealed( app ) {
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
			Screen.busy( button , async () => {
				await Transport.send( "exports.make" , { app: app.value , passphrase: phrase.value } );
				Manage.leave( Text.get( "moving.making" ) );
			} );
		} );
		return Build.card( Text.get( "moving.sealed" ) , Build.line( Text.get( "moving.sealed_help" ) , "mb-3" ) , form );
	},

	readable( app , apps ) {
		const [ said , buttons ] = [ Build.line( "" , "mt-2" ) , Build.buttons() ];
		said.setAttribute( "role" , "status" );
		const make = Build.button( Text.get( "moving.make" ) , async () => {
			const { name , slug } = apps.find( ( { slug } ) => slug === app.value );
			const file = new File( [ await this.pack( slug , ( done , all ) => { said.textContent = Text.get( "moving.progress" , { done , all } ); } ) ] , `${slug}-${new Date().toISOString().slice( 0 , 10 )}.zip` , { type: "application/zip" } );
			said.textContent = Text.get( "moving.ready" , { name , bytes: Build.bytes( file.size ) } );
			buttons.replaceChildren( make , Build.button( Text.get( "moving.save" ) , () => Dialogs.give( file ) , "btn-primary" ) );
		} );
		buttons.append( make );
		return Build.card( Text.get( "moving.readable" ) , Build.line( Text.get( "moving.readable_help" ) , "" ) , said , buttons );
	},

	json( value ) {
		return new Blob( [ JSON.stringify( value , null , 2 ) + "\n" ] );
	},

	// pack opens everything of an app and gives the zip file.
	async pack( slug , tell ) {
		await Owner.open();
		const page = await Page.openData( { app: slug } );
		const files = [];
		const all = [];
		for ( const collection of page.collections ) for ( const doc of await Docs.allOf( page , collection , null ) ) all.push( [ collection , doc ] );
		let done = 0;
		tell( done , all.length );
		await Files.each( all , async ( [ collection , doc ] ) => {
			files.push( ...await this.packDoc( page , collection , doc ) );
			tell( ++done , all.length );
		} );
		files.sort( ( one , other ) => Fields.compareTexts( one.path , other.path ) );
		const about = {
			kind: this.KIND,
			id: Transport.newId(),
			made_at: new Date().toISOString(),
			app: page.app,
			instance: page.instance.name,
			collections: page.collections.map( ( { name , new_docs } ) => ( { name , new_docs } ) ),
			left_out: [ "secrets" , "old copies" , "the trash" , "what can be undone" , "small copies of files" ],
		};
		return Zip.make( [
			{ path: `about.json` , blob: this.json( about ) },
			{ path: `config.yaml` , blob: new Blob( [ page.settings ] ) },
			...await this.code( slug ),
			...files,
		] );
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
		packed.push( { path: `docs/${collection.name}/${id}.json` , blob: this.json( { id , created_at , changed_at , delete_at , data: copy.dataOf( doc ) , files } ) } );
		return packed;
	},

	async code( app ) {
		const { items } = await Transport.send( "exports.code" , { app } );
		const files = [];
		for ( const { piece , path } of items ) {
			const { beside } = await Transport.exchange( "exports.code" , { app , piece , path } , new Uint8Array() );
			files.push( { path: `code/${piece}/${path}` , blob: new Blob( [ beside ] ) } );
		}
		return files;
	},
};
