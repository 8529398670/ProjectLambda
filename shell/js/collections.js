// The Collections screen.
const CollectionList = {
	HEADING: "collections.heading",

	instances: [],

	async show() {
		const { items , instances } = await Transport.send( "collections.all" );
		this.instances = instances;
		const cards = instances.map( ( { id , name } ) => {
			const own = items.filter( ( { instance } ) => instance.id === id );
			return Build.card( name , Build.rows( own.map( ( one ) => this.row( one ) ) , Text.get( "collections.empty" ) ) );
		});
		const add = Build.button( Text.get( "collections.add" ) , () => Manage.enter( () => this.add() ) , "btn-primary" );
		return [ ...cards , Build.buttons( add ) ];
	},

	row( one ) {
		const details = [ one.new_docs === "host-readable" ? Text.get( "collections.host_readable" ) : Text.get( "collections.end_to_end" ) , this.usedBy( one ) ];
		return Build.row( { icon: "collection" , name: one.name , details , open: () => Manage.enter( () => this.one( one ) ) } );
	},

	usedBy( { used_by } ) {
		return used_by.length > 0 ? Text.get( "collections.used_by" , { names: used_by.join( ", " ) } ) : Text.get( "collections.unused" );
	},

	// send saves one. If its old copies and its trash would go with that, it asks first.
	async send( input ) {
		try {
			return await Transport.send( "collections.save" , input );
		} catch ( error ) {
			if ( error.code !== "not_sure" ) throw error;
			const { docs , has_writers } = error.details ?? {};
			const about = has_writers === undefined ? "forget" : has_writers ? "give" : "take";
			const isYes = await Ask.show( Text.get( `collections.${about}_heading` ) , Text.get( `collections.${about}_text` , { count: docs } ) , Text.get( `collections.${about}_yes` ) , Text.get( "pieces.cancel" ) );
			if ( !isYes ) throw error;
			return Transport.send( "collections.save" , { ...input , is_sure: true } );
		}
	},

	editor( text , where ) {
		return new Editor( {
			text,
			look: ( input ) => Transport.send( "collections.look" , input ),
			form: ( editor ) => this.form( editor ),
			save: async ( now ) => ( await this.send( { ...where() , text: now , base: text } ) ).problems,
		});
	},

	form( editor ) {
		const readers = [ [ "end-to-end" , Text.get( "collections.end_to_end" ) ] , [ "host-readable" , Text.get( "collections.host_readable" ) ] ];
		return [
			editor.line( Text.get( "collections.name" ) , [ "name" ] , Text.get( "collections.name_help" ) ),
			editor.choice( Text.get( "collections.new_docs" ) , [ "new_docs" , "encryption" ] , readers , "end-to-end" , Text.get( "collections.new_docs_help" ) ),
			editor.lines( Text.get( "collections.written_by" ) , [ "written_by" ] , Text.get( "collections.written_by_help" ) ),
			editor.line( Text.get( "collections.storage" ) , [ "storage" ] , Text.get( "collections.storage_help" ) ),
			editor.lines( Text.get( "collections.filter" ) , [ "indexes" , "filter" ] , Text.get( "collections.filter_help" ) ),
			editor.lines( Text.get( "collections.text" ) , [ "indexes" , "text" ] , Text.get( "collections.text_help" ) ),
			editor.line( Text.get( "collections.name_field" ) , [ "name_field" ] , Text.get( "collections.name_field_help" ) ),
			editor.line( Text.get( "collections.keep_trash" ) , [ "keep_trash" ] , Text.get( "collections.keep_trash_help" ) ),
			editor.line( Text.get( "collections.delete_after" ) , [ "delete_after" ] , Text.get( "collections.delete_after_help" ) ),
			editor.toggle( Text.get( "collections.throwaway" ) , [ "throwaway" ] , false ),
			editor.choice( Text.get( "collections.offline" ) , [ "offline" ] , [ "edit" , "read" , "off" ].map( ( one ) => [ one , Text.get( `collections.offline_${one}` ) ] ) , String( editor.value( [ "throwaway" ] ) ) === "true" ? "off" : "edit" , Text.get( "collections.offline_help" ) ),
			editor.choice( Text.get( "collections.clash" ) , [ "clash" ] , [ "ask" , "last" , "first" ].map( ( one ) => [ one , Text.get( `collections.clash_${one}` ) ] ) , "ask" , Text.get( "collections.clash_help" ) ),
		];
	},

	async add() {
		const instance = Build.select( this.instances.map( ( { id , name } ) => [ id , name ] ) , this.instances[ 0 ]?.id );
		const editor = this.editor( "" , () => ( { instance: instance.value } ) );
		return [ Text.get( "collections.add" ) , Build.card( "" , Build.field( Text.get( "collections.instance" ) , instance ) ) , await editor.open() ];
	},

	async one( one ) {
		const place = { instance: one.instance.id , id: one.id };
		const [ count , editor , ...modes ] = await Promise.all( [ Transport.send( "collections.count" , place ) , this.editor( one.text , () => place ).open() , ...one.accounts.map( ( account ) => this.mode( one , account ) ) ] );
		const left = one.new_docs === "host-readable" ? count.sealed : count.docs - count.sealed;
		const holds = Text.get( "collections.holds" , { docs: count.docs , bytes: Build.bytes( count.bytes ) , files: count.files , file_bytes: Build.bytes( count.file_bytes ) } );
		const remove = Devices.button( "devices.remove" , async () => {
			await Transport.send( "collections.remove" , place );
			Manage.leave( Text.get( "collections.removed" ) );
		});
		return [
			`${one.name} · ${one.instance.name}`,
			Build.card( "" , Build.line( holds , "" ) , left > 0 && Build.line( Text.get( one.new_docs === "host-readable" ? "collections.left_closed" : "collections.left_open" , { count: left } ) , "" ) , Build.line( Text.get( "collections.holds_old" , { copies: Build.bytes( count.copy_bytes ) , trash: Build.bytes( count.trash_bytes ) } ) , "" ) , Build.line( this.usedBy( one ) ) ),
			...( one.is_written ? [ await this.trash( place ) ] : modes ),
			editor,
			Build.card( Text.get( "collections.remove_heading" ) , Build.line( Text.get( "collections.remove_help" ) , "" ) , Build.buttons( remove ) ),
		];
	},

	// trash shows what the lambdas deleted where nobody else can. Nothing of what is in it is shown.
	async trash( place ) {
		const { items , next } = await Transport.send( "collections.trash" , { ...place , limit: 50 } );
		const rows = items.map( ( { id , through , deleted } ) => {
			const restore = Build.button( Text.get( "trash.restore" ) , async () => {
				await Transport.send( "collections.restore" , { ...place , doc: id } );
				await Trash.done( "trash.restored" );
			});
			restore.setAttribute( "aria-description" , id );
			const by = through && Text.get( "collections.deleted_by" , { name: through } );
			return Build.row( { icon: "collection" , name: id , details: [ Text.get( "collections.deleted_at" , Trash.times( deleted ) ) , by ].filter( Boolean ) , buttons: [ restore ] } );
		});
		const more = next && Build.line( Text.get( "collections.trash_more" ) , "" );
		return Build.card( Text.get( "trash.heading" ) , Build.rows( rows , Text.get( "trash.empty" ) ) , more );
	},

	// mode shows whether the owner signed that the host can read what is saved here. The
	// settings alone do not let it, because the host could change those.
	async mode( one , { id: account , name , mode } ) {
		const heading = [ Text.get( "ask.mode_heading" ) , one.accounts.length > 1 && name ].filter( Boolean ).join( " · " );
		let [ page , found ] = [];
		try {
			page = await Page.openAccount( account );
			found = await Docs.modeOf( page , { id: one.id , mode } );
		} catch ( error ) {
			if ( error.code !== "docs_closed" ) throw error;
			return Build.card( heading , Build.line( Text.get( "home.closed" ) , "" ) );
		}
		const { isReadable } = found;
		const sign = async ( allows ) => {
			const lookAgain = async () => {
				const now = ( await Transport.send( "collections.all" ) ).items.find( ( { id } ) => id === one.id );
				return { ...now ?? one , mode: ( now ?? one ).accounts.find( ( { id } ) => id === account )?.mode };
			};
			const send = ( mode ) => Transport.send( "collections.set_mode" , { instance: one.instance.id , id: one.id , account , ...mode } );
			await Docs.signMode( page , { ...one , mode } , allows , send , lookAgain );
			Manage.leave( Text.get( "editor.saved" ) );
		};
		const change = Build.button( isReadable ? Text.get( "collections.end_mode" ) : Text.get( "ask.allow" ) , () => sign( !isReadable ) );
		// The question about docs from before is asked once for each signature.
		const again = isReadable && Build.button( Text.get( "collections.ask_again" ) , () => sign( true ) );
		return Build.card( heading , Build.line( isReadable ? Text.get( "collections.is_allowed" ) : Text.get( "collections.not_allowed" ) , "" ) , Build.buttons( change , again ) );
	},
};
