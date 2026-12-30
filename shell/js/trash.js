// The Trash screen: the deleted docs and files of an app, and for the owner what was removed
// from the host.
const Trash = {
	HEADING: "trash.heading",
	// Everyone has one, not only the owner.
	isOwn: true,

	KINDS: {
		app: [ "trash.kind_app" , "grid" ],
		instance: [ "trash.kind_instance" , "buildings" ],
		collection: [ "trash.kind_collection" , "collection" ],
		repo: [ "trash.kind_repo" , "git" ],
	},

	// How many docs of a collection it asks for at once.
	STEP: 50,

	// Where the page is that was open last.
	path: "",
	account: undefined,

	async show() {
		// At its own address there is only the one app.
		if ( Shell.main ) return [ await this.ofApp( this.path || "/" , this.account ) ];
		const [ { items , accounts } , removed ] = await Promise.all( [ Transport.send( "apps.list" ) , this.removed() ] );
		// Each account has a trash of its own in an app.
		const here = items.filter( ( { address } ) => !address ).flatMap( ( app ) => app.opens_as.map( ( id ) => {
			const account = accounts.find( ( one ) => one.id === id );
			return { slug: app.slug , id , name: accounts.length > 1 ? `${app.name} · ${Switch.nameOf( account )}` : app.name };
		}));
		const box = Build.make( "div" , "" );
		const draw = async ( { slug , id } ) => { box.replaceChildren( await this.ofApp( slug === slugOf( this.path ) && id === this.account ? this.path : "/" + slug , id ) ); };
		const slugOf = ( path ) => path.split( "/" )[ 1 ] ?? "";
		const open = Math.max( 0 , here.findIndex( ( { slug , id } ) => slug === slugOf( this.path ) && id === this.account ) );
		const choice = Build.select( here.map( ( { name } , at ) => [ String( at ) , name ] ) , here.length > 0 ? String( open ) : "" );
		choice.addEventListener( "change" , () => Screen.busy( choice , () => draw( here[ choice.value ] ) ) );
		if ( here.length > 0 ) await draw( here[ open ] );
		return [
			here.length > 1 && Build.card( "" , Build.field( Text.get( "trash.app" ) , choice ) ),
			box,
			removed && Build.card( Text.get( "trash.host" ) , Build.rows( removed.map( ( one ) => this.ofHost( one ) ) , Text.get( "trash.empty" ) ) ),
		];
	},

	// removed gives what the owner removed, and null to anyone else.
	async removed() {
		try {
			return ( await Transport.send( "trash.list" ) ).items;
		} catch ( error ) {
			if ( error.code !== "not_allowed" ) throw error;
			return null;
		}
	},

	times( { at , until } ) {
		return { time: Build.time( at ) , until: Build.time( until ) };
	},

	buttons( name , restore , purge ) {
		const both = [ restore && Build.button( Text.get( "trash.restore" ) , restore ) , purge && Devices.button( "trash.purge" , purge ) ].filter( Boolean );
		for ( const button of both ) button.setAttribute( "aria-description" , name );
		return both;
	},

	// done draws the screen again and says something.
	async done( text ) {
		Manage.said = Text.get( text );
		await Shell.open();
	},

	ofHost( { kind , id , name , instance , docs , at , until } ) {
		const [ text , icon ] = this.KINDS[ kind ];
		const restore = async () => {
			const { problem } = await Transport.send( "trash.restore" , { id } );
			if ( problem ) throw new HostError( 400 , { code: "" , message: Build.sentence( problem ) } );
			await this.done( "trash.restored" );
		};
		const purge = async () => {
			await Transport.send( "trash.purge" , { id } );
			await this.done( "trash.purged" );
		};
		return Build.row( { icon , name , details: [ Text.get( text , { instance , docs , ...this.times( { at , until } ) } ) ] , buttons: this.buttons( name , restore , purge ) } );
	},

	// ofApp is the trash of one page, with the docs that its key reaches.
	async ofApp( path , account ) {
		const page = await Page.openApart( path , account );
		const lists = page.collections.map( ( collection ) => ( { collection , docs: [] , files: [] , next: "" } ) );
		const card = Build.card( page.app.name );
		const inside = card.firstElementChild;
		const heading = inside.firstElementChild;
		const draw = () => inside.replaceChildren( heading , ...this.list( page , lists , draw ) );
		try {
			await Promise.all( lists.map( ( list ) => this.load( page , list , true ) ) );
		} catch ( error ) {
			if ( error.code !== "docs_closed" ) throw error;
			inside.append( Build.line( Text.get( "trash.closed" ) , "" ) );
			return card;
		}
		draw();
		return card;
	},

	// ask uses a verb as the page does.
	async ask( page , module , verb , input ) {
		const envelope = await module.answer( page , { verb , input , action_id: Transport.newId() , idempotency_key: Transport.newId() } );
		if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
		return envelope.result;
	},

	async load( page , list , isFirst ) {
		const { name } = list.collection;
		const [ docs , files ] = await Promise.all( [
			this.ask( page , Docs , "docs.trash" , { collection: name , limit: this.STEP , cursor: list.next } ),
			isFirst ? this.ask( page , Files , "files.trash" , { collection: name } ) : { items: list.files },
		]);
		list.docs.push( ...docs.items );
		Object.assign( list , { next: docs.next , files: files.items } );
	},

	list( page , lists , draw ) {
		const rows = lists.flatMap( ( { collection , docs , files } ) => [
			...docs.map( ( doc ) => ( { at: doc.deleted.at , row: () => this.doc( page , collection , doc ) } ) ),
			...files.map( ( file ) => ( { at: file.deleted.at , row: () => this.file( page , collection , file ) } ) ),
		]);
		rows.sort( ( one , other ) => Fields.compareTexts( other.at , one.at ) );
		const rest = lists.filter( ( { next } ) => next );
		const more = rest.length > 0 && Build.button( Text.get( "trash.more" ) , async () => {
			await Promise.all( rest.map( ( list ) => this.load( page , list , false ) ) );
			draw();
		});
		const mine = lists.filter( ( { collection , docs , files } ) => collection.access === "write" && docs.length + files.length > 0 );
		const canPurge = mine.some( ( { docs , files } ) => [ ...docs , ...files ].some( ( { deleted } ) => deleted.can_purge !== false ) );
		const all = canPurge && Devices.button( "trash.all" , async () => {
			for ( const { collection: { name } , docs , files } of mine ) {
				while ( docs.length > 0 && ( await this.ask( page , Docs , "docs.purge" , { collection: name , all: true } ) ).more );
				while ( files.length > 0 && ( await this.ask( page , Files , "files.purge" , { collection: name , all: true } ) ).more );
			}
			await this.done( "trash.purged" );
		});
		return [ Build.rows( rows.map( ( { row } ) => row() ) , Text.get( "trash.empty" ) ) , ( more || all ) && Build.buttons( more , all ) ].filter( Boolean );
	},

	doc( page , collection , { id , data , deleted } ) {
		const name = Fields.nameOf( data , collection.name_field ) || Text.get( "trash.no_name" );
		const text = Text.get( deleted.by ? "trash.doc" : "trash.ended" , { collection: collection.name , ...this.times( deleted ) } );
		return this.own( page , Docs , "docs" , collection , { collection: collection.name , id } , { icon: "file-text" , name , text , canPurge: deleted.can_purge !== false } );
	},

	file( page , collection , { id , name , deleted } ) {
		const text = Text.get( "trash.file" , { collection: collection.name , ...this.times( deleted ) } );
		return this.own( page , Files , "files" , collection , { file: id } , { icon: "paperclip" , name , text , canPurge: deleted.can_purge !== false } );
	},

	// own has no button for deleting for good if somebody else decides about that.
	own( page , module , kind , { access } , input , { icon , name , text , canPurge } ) {
		const work = ( verb , said ) => access === "write" && ( async () => {
			await this.ask( page , module , `${kind}.${verb}` , input );
			await this.done( said );
		});
		return Build.row( { icon , name , details: [ text ] , buttons: this.buttons( name , work( "restore" , "trash.restored" ) , canPurge && work( "purge" , "trash.purged" ) ) } );
	},
};
