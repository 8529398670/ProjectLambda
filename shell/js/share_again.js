// Docs that came along from another instance, where others had them too. The host says who those
// were, so nothing is shared before the person has seen their names and said yes.
const ShareAgain = {
	// The accounts that were asked since the shell opened.
	asked: new Set(),

	async keepUp( page ) {
		if ( Shell.main || this.asked.has( page.me.id ) ) return;
		const { items } = await Docs.ask( page , "docs.shared_before" , {} );
		if ( items.length === 0 ) return;
		this.asked.add( page.me.id );
		// An app knows only its own collections.
		const all = await Page.openAccount( page.me.id );
		const context = await Sharing.open( all );
		const isYes = await Ask.show( Text.get( "share_again.heading" ) , await this.say( context , items ) , Text.get( "sharing.share" ) , Text.get( "ask.no" ) );
		if ( isYes === null ) return;
		const forget = async ( some ) => { for ( const { uuid } of some ) await Docs.ask( all , "docs.forget_before" , { uuid } ); };
		if ( !isYes ) await forget( items );
		else for ( const same of Map.groupBy( items , ( { collection , members } ) => JSON.stringify( [ collection , members ] ) ).values() ) {
			for ( let at = 0; at < same.length; at += Sharing.AT_ONCE ) {
				const some = same.slice( at , at + Sharing.AT_ONCE );
				await this.share( all , some );
				await forget( some );
			}
		}
		this.asked.delete( page.me.id );
		return this.keepUp( page );
	},

	// say has a part for all docs that the same people had in the same way.
	async say( context , items ) {
		const whoOf = ( { account , group } ) => account ?? group;
		const names = await Sharing.names( context , [ ...new Set( items.flatMap( ( { members } ) => members.map( whoOf ) ) ) ] );
		const nameOf = ( one ) => Text.get( `share_again.${one.can === "read" ? "read" : "change"}` , { name: Sharing.nameOf( names , whoOf( one ) ) } );
		const parts = [ ...Map.groupBy( items , ( { members } ) => JSON.stringify( members ) ).values() ].map( ( some ) => Text.get( "share_again.part" , { count: some.length , names: Sharing.join( some[ 0 ].members.map( nameOf ) ) } ) );
		return [ Text.get( "share_again.body" ) , ...parts ].join( " " );
	},

	// share does it for docs of a collection that the same people had. Those that only one group had go
	// under one list together, like new docs that a group can see.
	async share( page , some ) {
		const { collection: id , members } = some[ 0 ];
		const collection = page.collections.find( ( one ) => one.id === id );
		if ( !collection ) return;
		const [ { group , can , manages , until } ] = members;
		if ( members.length === 1 && group && !manages && !until ) return this.under( page , collection , some.map( ( one ) => one.id ) , group , can );
		for ( const { id } of some ) await this.one( page , collection , id , members );
	},

	async under( page , collection , ids , group , can ) {
		const context = await Sharing.open( page );
		await Sharing.loadGroups( context , [ { group } ] );
		await Sharing.sureOf( page , context , [ { group } ] );
		const items = await Sharing.itemsOf( page , collection , ids );
		if ( items.some( ( { sealed } ) => sealed ) ) await Sharing.check( page , context , [ { group } ] );
		const list = await Sharing.listOf( page , context , collection , group , can );
		const sealed = items.filter( ( item ) => item.sealed ).map( ( item ) => Sharing.moving( collection , item , list ) );
		const act = { action_id: Transport.newId() };
		if ( sealed.length > 0 ) await Docs.inTurn( sealed , () => Docs.write( page , sealed , act ) );
		for ( const item of items.filter( ( item ) => !item.sealed ) ) await Sharing.move( page , collection , item , list , act , true );
	},

	async one( page , collection , doc , members ) {
		const changes = members.map( ( { account , group , can , manages , until } ) => ( { ...account ? { account } : { group } , can , ...manages && { manages } , ...until && { until } } ) );
		await Sharing.change( page , await Sharing.open( page ) , collection , doc , changes , { action_id: Transport.newId() } , true );
	},
};
