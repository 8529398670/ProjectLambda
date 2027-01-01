// The Instances screen: making, renaming and removing them, and the owner's own accounts in each.
const InstanceList = {
	HEADING: "instances.heading",

	async show() {
		const [ { items } , { items: accounts } ] = await Promise.all( [ Transport.send( "instances.all" ) , Transport.send( "accounts.list" ) ] );
		await Called.hearPlaces( items );
		const rows = items.map( ( one ) => {
			const own = accounts.filter( ( { instance } ) => instance.id === one.id );
			return Build.row( { icon: "buildings" , name: one.name , details: [ this.holds( one ) ] , open: () => Manage.enter( () => this.one( one , own , items.length > 1 , InstanceMerge.of( one , items , accounts ) ) ) } );
		});
		const add = Build.button( Text.get( "instances.add" ) , () => Manage.enter( () => this.add( items , accounts ) ) , "btn-primary" );
		return [ Build.card( "" , Build.line( Text.get( "instances.body" ) , "mb-3" ) , Build.rows( rows , "" ) , Build.buttons( add ) ) , ...await Linked.cards() ];
	},

	holds( { people , docs , apps } ) {
		return Text.get( "instances.holds" , { people , docs , apps: apps.length } );
	},

	// form makes a card with a button that sends what is in it.
	form( heading , button , work , ...inside ) {
		const send = Build.make( "button" , "btn btn-primary" , button );
		const form = Build.make( "form" , "" , ...inside , Build.buttons( send ) );
		form.addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			Screen.busy( send , work );
		});
		return Build.card( heading , form );
	},

	name( value ) {
		return Object.assign( Build.input( value ) , { required: true , maxLength: 80 } );
	},

	roles( value ) {
		return Build.select( PeopleList.ROLES.map( ( role ) => [ role , PeopleList.roleName( role ) ] ) , value );
	},

	async one( one , own , canRemove , merge = null ) {
		const name = this.name( one.name );
		const rename = this.form( Text.get( "instances.name" ) , Text.get( "editor.save" ) , async () => {
			await Transport.send( "instances.rename" , { id: one.id , name: name.value } );
			await Called.learnPlace( one.id , name.value.trim() , own );
			Manage.leave( Text.get( "editor.saved" ) );
		} , Build.field( Text.get( "instances.name" ) , name , Text.get( "instances.name_help" , { short_name: one.short_name } ) ) );

		const [ called , role ] = [ this.name( "" ) , this.roles( "owner" ) ];
		const accounts = this.form( Text.get( "instances.accounts" ) , Text.get( "instances.add_account" ) , async () => {
			await this.makeAccount( one.id , called.value , role.value );
			Manage.leave( Text.get( "instances.account_made" ) );
		},
			Build.rows( own.map( ( account ) => Build.row( { icon: "person" , name: account.name , details: [ PeopleList.roleName( account.role ) ] } ) ) , Text.get( "instances.no_account" ) ),
			Build.line( Text.get( "instances.accounts_help" ) , "my-3" ),
			Build.field( Text.get( "instances.account_name" ) , called ),
			Build.field( Text.get( "instances.role" ) , role , Text.get( "instances.role_help" ) ),
		);

		const remove = canRemove && Devices.button( "devices.remove" , async () => {
			await Transport.send( "instances.remove" , { id: one.id } );
			Manage.leave( Text.get( "instances.removed" ) );
		});
		const said = Text.get( canRemove ? "instances.remove_help" : "instances.only_one" , { people: one.people , docs: one.docs } );
		const people = Build.card( Text.get( "people.heading" ) , Build.line( Text.get( "people.body" ) , "" ) , Build.buttons( Build.button( Text.get( "people.link" ) , () => PeopleList.open( one.id ) ) ) );
		const groups = canRemove && await CarryGroup.of( one );
		return [ one.name , rename , people , accounts , groups , merge , Build.card( Text.get( "instances.remove_heading" ) , Build.line( said , "" ) , remove && Build.buttons( remove ) ) ];
	},

	add( instances , accounts ) {
		const name = this.name( "" );
		const from = Build.select( [ [ "" , Text.get( "instances.from_nothing" ) ] , ...instances.map( ( { id , name } ) => [ id , name ] ) ] );
		// What was unticked, of the one that is chosen.
		const parts = Build.make( "div" , "" );
		let left = new Set();
		const listOf = ( heading , items ) => items.length > 0 && Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , Text.get( heading ) ) , ...items.map( ( { id , name } ) => Build.check( name , true , ( isOn ) => { if ( isOn ) left.delete( id ); else left.add( id ); } ) ) );
		const chosen = () => {
			const { apps = [] , collections = [] } = instances.find( ( { id } ) => id === from.value ) ?? {};
			return { apps , collections: collections.map( ( name ) => ( { id: name , name } ) ) };
		};
		from.addEventListener( "change" , () => {
			left = new Set();
			const { apps , collections } = chosen();
			parts.replaceChildren( ...[ from.value && Build.line( Text.get( "instances.from_help" ) , "mb-3" ) , listOf( "apps.heading" , apps ) , listOf( "collections.heading" , collections ) ].filter( Boolean ) );
		});
		let isMine = true;
		const form = this.form( "" , Text.get( "instances.add" ) , async () => {
			// Without the keys for it there would be an instance that nobody is in.
			if ( isMine ) await this.checkKeys();
			const { apps , collections } = chosen();
			const wanted = ( items ) => items.map( ( { id } ) => id ).filter( ( id ) => !left.has( id ) );
			const made = await Transport.send( "instances.make" , { name: name.value , ...from.value && { from: from.value , apps: wanted( apps ) , collections: wanted( collections ) } } );
			if ( isMine ) await this.makeAccount( made.instance.id , accounts[ 0 ]?.name ?? made.instance.name , "owner" );
			Manage.leave( made.left_out.length > 0 ? made.left_out.map( ( text ) => Build.sentence( text ) ).join( " " ) : Text.get( "instances.made" ) );
		},
			Build.field( Text.get( "instances.name" ) , name ),
			Build.field( Text.get( "instances.from" ) , from ),
			parts,
			Build.check( Text.get( "instances.with_account" ) , true , ( isOn ) => { isMine = isOn; } ),
		);
		return [ Text.get( "instances.add" ) , form ];
	},

	async checkKeys() {
		await Owner.open();
		if ( !Owner.isOpen ) throw Keys.closed();
	},

	makeAccount( instance , name , role ) {
		return this.withKeys( ( keys ) => Transport.send( "accounts.make" , { name , instance , role , ...keys } ) );
	},

	// withKeys makes the keys of a new account here, because the host never sees them.
	async withKeys( send ) {
		await this.checkKeys();
		const id = Transport.newId();
		for ( let left = Owner.TRIES; left > 0; left-- ) {
			await Owner.catchUp();
			const keys = await Owner.account( id , Owner.version.list.key_number , Owner.secret );
			try {
				await send( keys );
			} catch ( error ) {
				// Another device made a newer owner key in the meantime.
				if ( error.code !== "changed" ) throw error;
				continue;
			}
			await Owner.catchUp();
			return id;
		}
		throw Owner.changed();
	},
};
