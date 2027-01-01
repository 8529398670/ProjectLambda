// Making one group of two, for whoever manages both, and taking that apart. The docs of one come under
// the other, and its people are on that one's list. What the host has for it is in
// src/docs/joining.rs. It only starts and goes on when the person presses something, because the host
// could say that a group goes into another one to have its docs shown to others.
const GroupMerge = {
	// field is what the screen of a group has to merge it into another one. That one stays.
	field( page , group , groups ) {
		const others = groups.filter( ( one ) => one.id !== group.id && one.manages && !one.is_everyone );
		if ( others.length === 0 ) return [];
		const into = Build.select( others.map( ( { id , name } ) => [ id , name ] ) , others[ 0 ].id );
		const look = SharingPanel.button( Text.get( "group_merge.look" ) , () => {} , () => this.preview( page , group , others.find( ( { id } ) => id === into.value ) ) );
		return [ Build.field( Text.get( "group_merge.into" ) , into , Text.get( "group_merge.help" , { name: group.name } ) ) , Build.buttons( look ) ];
	},

	// together gives the members of both groups. Whoever is in both has the lesser right, or with
	// `takesMore` the greater one, and the end that the group that stays has for them.
	together( members , others , takesMore ) {
		const all = new Map( members.map( ( member ) => [ ListText.whoOf( member ) , member ] ) );
		for ( const other of others ) {
			const own = all.get( ListText.whoOf( other ) );
			all.set( ListText.whoOf( other ) , own ? this.one( own , other , takesMore ) : other );
		}
		return [ ...all.values() ];
	},

	one( own , other , takesMore ) {
		const rank = ( { can , manages } ) => ListText.RIGHTS.indexOf( can ) + ( manages ? 1 : 0 );
		const { can , manages } = rank( other ) > rank( own ) === takesMore ? other : own;
		const { until } = own;
		const who = { account: own.account , can };
		if ( manages && !until ) return { ...who , manages: true };
		return { ...who , ...until && { until } };
	},

	// both loads the two groups as they are signed, and checks that this account manages them.
	async both( page , from , into ) {
		const context = await Sharing.open( page );
		await Sharing.loadGroups( context , [ { group: from } , { group: into } ] , true );
		const { lists } = context;
		if ( [ from , into ].some( ( id ) => lists.newest( id ).kind !== "group" || !lists.rights( id )?.manages ) ) throw Sharing.refuse( "not_allowed" , Text.get( "group_merge.not_both" ) );
		return context;
	},

	// preview says what happens, and who can open more than before.
	async preview( page , from , into , takesMore = false ) {
		const context = await this.both( page , from.id , into.id );
		const [ others , members ] = [ from , into ].map( ( { id } ) => context.lists.newest( id ).members );
		const { docs , shared } = await Docs.ask( page , "groups.joined" , { id: from.id } );
		const isIn = ( some , one ) => some.some( ( { account } ) => account === one.account );
		const found = await Sharing.names( context , [ ...others , ...members ].map( ( { account } ) => account ) );
		const names = ( some ) => Sharing.join( some.map( ( { account } ) => Sharing.nameOf( found , account ) ) );
		const [ came , there ] = [ others.filter( ( one ) => !isIn( members , one ) ) , members.filter( ( one ) => !isIn( others , one ) ) ];
		const clashes = others.filter( ( one ) => members.some( ( own ) => own.account === one.account && ( own.can !== one.can || Boolean( own.manages ) !== Boolean( one.manages ) ) ) );
		const say = { name: from.name , into: into.name };
		const lines = [
			Text.get( "group_merge.docs" , { ...say , count: docs } ),
			came.length > 0 && Text.get( "group_merge.come" , { ...say , names: names( came ) } ),
			there.length > 0 && docs > 0 && Text.get( "group_merge.see" , { ...say , names: names( there ) } ),
			shared > 0 && Text.get( "group_merge.shared" , { ...say , count: shared } ),
			Text.get( "group_merge.back" ),
		];
		const back = () => SharingPanel.drawGroup( page , into.id );
		const rights = Build.select( [ [ "less" , Text.get( "merge.less" ) ] , [ "more" , Text.get( "merge.more" ) ] ] , takesMore ? "more" : "less" );
		return [
			Text.get( "group_merge.title" , say ),
			...lines.filter( Boolean ).map( ( text ) => Build.line( text , "mb-2" ) ),
			clashes.length > 0 && Build.field( Text.get( "group_merge.rights" , { names: names( clashes ) } ) , rights ),
			Build.buttons(
				SharingPanel.button( Text.get( "group_merge.start" ) , () => this.start( page , from.id , into.id , rights.value === "more" ) , back , "btn-primary" ),
				SharingPanel.button( Text.get( "ask.no" ) , () => {} , () => SharingPanel.drawGroup( page , from.id ) ),
			),
		];
	},

	async start( page , from , into , takesMore = false ) {
		const context = await this.both( page , from , into );
		const others = context.lists.newest( from ).members;
		await Sharing.sureOf( page , context , others , [ from , into ] );
		const added = others.filter( ( { account } ) => !ListText.member( context.lists.newest( into ) , `account ${account}` ) );
		await Sharing.check( page , context , added );
		await Docs.ask( page , "groups.join" , { id: from , into } );
		await Sharing.save( page , context , { id: into } , ( now ) => this.together( now , others , takesMore ) );
		return this.bring( page , from , into );
	},

	// joined gives the groups that are a part of one now.
	async joined( page , into ) {
		const { items } = await Docs.ask( page , "groups.joined" , {} );
		return items.filter( ( one ) => one.into === into );
	},

	// rows shows them, with what can be done about each.
	rows( page , items ) {
		const rows = items.map( ( one ) => {
			const apart = SharingPanel.button( Text.get( "group_merge.apart" ) , async () => {
				if ( one.is_parting || await Ask.show( one.name , Text.get( "group_merge.apart_question" , { name: one.name } ) , Text.get( "group_merge.apart" ) , Text.get( "ask.no" ) ) ) await this.apart( page , one );
			});
			const rest = one.left > 0 && !one.is_parting && SharingPanel.button( Text.get( "group_merge.rest" ) , () => this.bring( page , one.id , one.into ) );
			const details = [ one.is_parting ? Text.get( "group_merge.parting" ) : Merge.day( one.at ) , one.left > 0 && Text.get( "group_merge.left" , { count: one.left } ) ];
			return Build.row( { icon: "people" , name: one.name , details: details.filter( Boolean ) , buttons: [ rest , apart ].filter( Boolean ) } );
		});
		return [ Build.line( Text.get( "group_merge.joined" ) , "mt-3" ) , Build.rows( rows , "" ) ];
	},

	// bring puts the docs under the group where they go, and `back` has them go back to the one that they
	// came from. The host says which wait, and only those go that are under the other one.
	async bring( page , from , into , back = false ) {
		// An app knows only its own collections.
		const all = await Page.openAccount( page.me.id );
		const context = await this.both( all , from , into );
		const [ old , to ] = back ? [ into , from ] : [ from , into ];
		await Sharing.check( all , context , [ { group: to } ] );
		const sent = new Set();
		for ( ; ; ) {
			const { items , left } = await Docs.ask( all , "groups.join_due" , { id: from } );
			const next = items.filter( ( { collection , id } ) => !sent.has( `${collection} ${id}` ) );
			if ( next.length === 0 ) {
				if ( left > 0 ) throw Sharing.refuse( "changed" , Text.get( "group_merge.some_left" , { count: left } ) , 409 );
				return;
			}
			for ( const { collection , id } of next ) sent.add( `${collection} ${id}` );
			for ( const collection of all.collections ) {
				const ids = next.filter( ( one ) => one.collection === collection.id ).map( ( { id } ) => id );
				if ( ids.length > 0 ) await this.put( all , context , collection , ids , old , to );
			}
		}
	},

	async put( page , context , collection , ids , old , to ) {
		const found = await Sharing.itemsOf( page , collection , ids );
		const items = found.filter( ( { list } ) => list?.id === old );
		await context.lists.load( context.ask , items.map( ( { list } ) => ( { id: list.id , number: list.number } ) ) );
		const sealed = items.filter( ( item ) => item.sealed ).map( ( item ) => Sharing.moving( collection , item , to ) );
		const act = { action_id: Transport.newId() };
		if ( sealed.length > 0 ) await Docs.inTurn( sealed , () => Docs.write( page , sealed , act ) );
		for ( const item of items.filter( ( item ) => !item.sealed ) ) await Sharing.move( page , collection , item , to , act , true );
	},

	// apart gives the docs back first, and then takes everybody off who only came with the group. Whoever
	// was given another right since keeps that.
	async apart( page , { id , into , before } ) {
		await this.both( page , id , into );
		await Docs.ask( page , "groups.part" , { id } );
		await this.bring( page , id , into , true );
		const context = await this.both( page , id , into );
		const { versions } = context.lists.lists.get( into );
		// The version after that one is what the merge made.
		const [ old , made ] = [ versions[ before - 1 ]?.list , versions[ before ]?.list ];
		if ( old && made ) {
			const change = ( now ) => this.without( now , old.members , made.members );
			const now = context.lists.newest( into ).members;
			const next = change( now );
			const isSame = now.length === next.length && now.every( ( one ) => next.some( ( other ) => ListText.whoOf( one ) === ListText.whoOf( other ) && ListText.isSameMember( one , other ) ) );
			if ( !isSame ) await Sharing.save( page , context , { id: into } , change );
		}
		await Docs.ask( page , "groups.parted" , { id } );
	},

	without( now , old , made ) {
		const of = ( some , who ) => some.find( ( one ) => ListText.whoOf( one ) === who );
		return now.map( ( member ) => {
			const who = ListText.whoOf( member );
			const [ was , then ] = [ of( old , who ) , of( made , who ) ];
			if ( !then || !ListText.isSameMember( member , then ) ) return member;
			return was ?? null;
		}).filter( Boolean );
	},
};
