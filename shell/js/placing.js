// Who has the shared docs that come in with a file. Its accounts mean nothing on another host, so
// whoever brings it says who each of them is here, and the lists are made anew with those.
const Placing = {
	// choices asks for each person of a file who that is here. `of` gives the account, or "" for
	// nobody.
	async choices( page , people ) {
		if ( people.length === 0 ) return { fields: [] , of: () => "" };
		const { items } = await Transport.send( "members.list" , { instance: page.instance.id } );
		await Called.hear( page.instance.id , items );
		const others = items.filter( ( { id , is_over } ) => id !== page.me.id && !is_over ).map( ( { id , name } ) => [ id , name ] );
		const options = [ [ "" , Text.get( "moving.nobody" ) ] , [ page.me.id , Text.get( "moving.myself" ) ] , ...others ];
		const chosen = new Map();
		const fields = people.map( ( { account , name } ) => {
			const select = Build.select( options , options.some( ( [ id ] ) => id === account ) ? account : "" );
			chosen.set( account , select );
			return Build.field( Text.get( "moving.who_is" , { name: name || Text.get( "sharing.somebody" ) } ) , select );
		});
		return { fields: [ Build.line( Text.get( "moving.people" ) , "mt-3" ) , ...fields ] , of: ( account ) => chosen.get( account )?.value ?? "" };
	},

	// outline says who is on lists and in their groups, for a file. It gives the lists and the
	// people by their names.
	async outline( page , ids ) {
		if ( ids.length === 0 ) return { lists: [] , people: [] };
		const context = await Sharing.open( page );
		await context.lists.load( context.ask , ids.map( ( id ) => ( { id , number: 0 } ) ) );
		const all = [ ...new Set( ids.flatMap( ( id ) => [ id , ...( context.lists.newest( id )?.members ?? [] ).map( ( { group } ) => group ) ] ) ) ].filter( ( id ) => id && context.lists.newest( id ) );
		const accounts = Sharing.accountsOf( context.lists , all.flatMap( ( id ) => context.lists.newest( id ).members ) );
		const names = await Sharing.names( context , [ ...all.filter( ( id ) => context.lists.newest( id ).kind === "group" ) , ...accounts ] );
		return {
			lists: all.map( ( id ) => {
				const { kind , members } = context.lists.newest( id );
				return { id , kind , name: names.get( id )?.name ?? null , is_everyone: names.get( id )?.is_everyone === true , members };
			}),
			people: accounts.map( ( account ) => ( { account , name: names.get( account )?.name ?? "" } ) ),
		};
	},

	// listFor gives the list here that stands for one of a file, or null if nobody else is on it.
	// `from` is the ID of the file, and `of` says who is who.
	listFor( page , from , lists , of , id ) {
		page.placed ??= new Map();
		if ( !page.placed.has( id ) ) page.placed.set( id , this.make( page , from , lists , of , id ) );
		return page.placed.get( id );
	},

	async make( page , from , lists , of , id ) {
		const context = await Sharing.open( page );
		const { lists: own , ask , me } = context;
		const list = lists.find( ( one ) => one.id === id );
		if ( !list ) return null;
		if ( list.is_everyone ) {
			const everyone = Crypt.listFor( "list.everyone" , [ page.instance.id ] );
			await own.load( ask , [ { id: everyone , number: 0 } ] );
			if ( !own.newest( everyone ) ) return null;
			// Others can be there now than in the file.
			const isYes = await Ask.show( Text.get( "moving.everyone_heading" ) , Text.get( "moving.everyone" , { instance: page.instance.name } ) , Text.get( "moving.everyone_yes" ) , Text.get( "moving.everyone_no" ) );
			if ( isYes === null ) throw Sharing.saidNo( false );
			return isYes ? everyone : null;
		}
		const placed = new Map( [ [ me , Sharing.manager( me ) ] ] );
		for ( const { account , group , can , manages , until } of list.members ) {
			if ( until && Date.parse( until ) <= Date.now() ) continue;
			const who = group ? await this.listFor( page , from , lists , of , group ) : of( account );
			const before = placed.get( who );
			// Two of a file can be the same person here.
			if ( !who || before && ( before.manages || ListText.RIGHTS.indexOf( before.can ) >= ListText.RIGHTS.indexOf( can ) && !manages ) ) continue;
			placed.set( who , { ...group ? { group: who } : { account: who } , can , ...manages && { manages: true } , ...until && { until } } );
		}
		if ( placed.size === 1 ) return null;
		const members = [ ...placed.values() ];
		// It is the same one when the import goes on after a break, and nobody else can make it.
		const secret = Crypt.base64( Crypt.subkey( own.keys.all.get( own.keys.newest ).own , "account.lists" ) );
		const made = Crypt.listFor( "list.shared" , [ me , from , id ] , secret );
		await own.load( ask , [ { id: made } ] , true );
		if ( !own.newest( made ) ) {
			await Sharing.check( page , context , members );
			const { kind , name } = list;
			await Sharing.save( page , context , { id: made , kind , ...kind === "group" && { name: name || Text.get( "history.something" ) } } , () => members );
		}
		return made;
	},

	// share puts a doc that came in under its list.
	async share( page , collection , id , list , act ) {
		const item = await Sharing.itemOf( page , collection , id );
		if ( item.list?.id !== list ) await Sharing.move( page , collection , item , list , act );
	},
};
