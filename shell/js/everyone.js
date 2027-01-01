// The table of everyone whom somebody manages, in one instance or in all of them. Whoever is ticked
// can be changed together: first the host says who will change, and who will not and why, and only
// that is done.
const Everyone = {
	PART: 50,
	DAYS: [ 30 , 90 , 365 ],

	// What the table is asked for. It stays while the shell is open.
	asked: { search: "" , group: "" , role: "" , app: "" , unused_days: "" , sort: "name" },
	isEverywhere: false,

	// The accounts that are ticked, or all that the filter finds.
	chosen: new Map(),
	isAll: false,

	// What this tab changed of groups since the last other change, the newest one last. The host does
	// not know how to take that back, because a browser signs it.
	past: { undo: [] , redo: [] },

	filter( place ) {
		const { search , group , role , app , unused_days } = this.asked;
		return { search , role , app , ...!this.isEverywhere && { instance: place.id , group } , ...unused_days && { unused_days: Number( unused_days ) } };
	},

	// card shows the table for a place, with { groups , apps } of it. `hasMore` is for whoever manages
	// several instances.
	async card( place , { groups , apps } , hasMore , own ) {
		const [ rows , below , bar ] = [ Build.make( "div" , "shell-rows" ) , Build.make( "div" , "" ) , Build.make( "div" , "" ) ];
		this.choose( [] );
		const show = async ( cursor = "" ) => {
			const turn = this.turn = {};
			const { items , next , count } = await Transport.send( "everyone.list" , { ...this.filter( place ) , sort: this.asked.sort , cursor , limit: this.PART } );
			// Something else was asked for in the meantime.
			if ( this.turn !== turn ) return;
			for ( const { id , items: named } of this.named( items ) ) await Called.hear( id , named );
			if ( this.turn !== turn ) return;
			if ( !cursor ) {
				this.choose( [] );
				rows.replaceChildren();
			}
			rows.append( ...items.map( ( one ) => this.row( one , () => this.drawBar( bar , place , count , { groups , apps } ) ) ) );
			const more = next && Build.buttons( Build.button( Text.get( "everyone.more" ) , () => show( next ) ) );
			below.replaceChildren( ...[ count === 0 && Build.empty( Text.get( "people.nobody" ) ) , more ].filter( Boolean ) );
			this.drawBar( bar , place , count , { groups , apps } );
		};
		await show();
		const invite = own && Build.button( Text.get( "invites.make" ) , () => Manage.enter( () => Invites.form( { ...place , groups } , own ) ) , "btn-primary" );
		const card = Build.card( place.name , ...this.fields( place , { groups , apps } , hasMore , show ) , rows , below , bar , invite ? Build.buttons( invite ) : Build.line( Text.get( "invites.no_account" ) , "mt-3" ) );
		card.dataset.everyone = "";
		return card;
	},

	// named gives who is on some rows, by their instance.
	named( items ) {
		const all = new Map();
		for ( const { places } of items ) for ( const { account , name , instance , groups } of places ) {
			if ( !all.has( instance.id ) ) all.set( instance.id , [] );
			all.get( instance.id ).push( { id: account , name } , ...groups );
		}
		return [ ...all ].map( ( [ id , items ] ) => ( { id , items } ) );
	},

	fields( place , { groups , apps } , hasMore , show ) {
		const again = () => show().catch( ( error ) => Manage.tell( Screen.sayingOf( error ) ) );
		const find = Build.input( this.asked.search , "search" );
		find.placeholder = Text.get( "people.find" );
		find.setAttribute( "aria-label" , Text.get( "people.find" ) );
		find.classList.add( "mb-2" );
		let timer;
		find.addEventListener( "input" , () => {
			this.asked.search = find.value;
			clearTimeout( timer );
			timer = setTimeout( again , 200 );
		});
		const pick = ( name , options ) => {
			const select = Build.select( options , this.asked[ name ] );
			select.addEventListener( "change" , () => {
				this.asked[ name ] = select.value;
				again();
			});
			return Build.field( Text.get( `everyone.${name}` ) , select );
		};
		const any = [ "" , Text.get( "everyone.any" ) ];
		const known = ( items , value ) => items.some( ( { id } ) => id === value ) || !value;
		if ( !known( groups , this.asked.group ) ) this.asked.group = "";
		if ( !known( apps , this.asked.app ) ) this.asked.app = "";
		const ofGroup = groups.length > 0 && pick( "group" , [ any , ...groups.map( ( { id , name } ) => [ id , name ] ) ] );
		if ( ofGroup ) ofGroup.hidden = this.isEverywhere;
		const everywhere = hasMore && Build.check( Text.get( "everyone.everywhere" ) , this.isEverywhere , ( isOn ) => {
			this.isEverywhere = isOn;
			if ( ofGroup ) ofGroup.hidden = isOn;
			again();
		});
		const more = Build.more( Text.get( "everyone.filter" ) , Build.make( "div" , "shell-filter mt-2",
			pick( "role" , [ any , ...PeopleList.ROLES.map( ( role ) => [ role , PeopleList.roleName( role ) ] ) ] ),
			ofGroup,
			apps.length > 0 && pick( "app" , [ any , ...apps.map( ( { id , name } ) => [ id , name ] ) ] ),
			pick( "unused_days" , [ any , ...this.DAYS.map( ( days ) => [ String( days ) , Text.get( "everyone.days" , { count: days } ) ] ) ] ),
			pick( "sort" , [ "name" , "role" , "used" ].map( ( sort ) => [ sort , Text.get( `everyone.by_${sort}` ) ] ) ),
		));
		more.classList.add( "mb-2" );
		more.open = [ "role" , "group" , "app" , "unused_days" ].some( ( name ) => this.asked[ name ] );
		return [ find , everywhere , more ];
	},

	// row is one person. The tick is for every place on it that the caller may change.
	row( one , changed ) {
		const [ first ] = one.places;
		const mine = one.places.filter( ( { may_change } ) => may_change );
		const many = one.places.length > 1;
		const where = ( { role , instance , ends , is_over , groups } ) => [ PeopleList.roleName( role ) , many && instance.name , groups.map( ( { name } ) => name ).join( ", " ) , !is_over && ends && PeopleList.ending( { ends , is_over } ) ].filter( Boolean ).join( " · " );
		const row = Build.row( {
			name: one.name,
			details: [ one.is_self && Text.get( "everyone.you" ) , ...one.places.map( where ) , one.is_owner && first.role !== "owner" && Text.get( "people.of_owner" ) , one.used_at && Text.get( "people.used" , { time: Build.time( one.used_at ) } ) ],
			problem: one.places.filter( ( { is_over } ) => is_over ).map( ( place ) => PeopleList.ending( place ) )[ 0 ],
			open: () => Manage.enter( () => Person.show( first.account ) ),
		});
		const tick = Build.make( "input" , "form-check-input" );
		Object.assign( tick , { type: "checkbox" , disabled: mine.length === 0 } );
		tick.setAttribute( "aria-label" , Text.get( "everyone.pick" , { name: one.name } ) );
		tick.addEventListener( "change" , () => {
			this.isAll = false;
			for ( const { account , role } of mine ) if ( tick.checked ) this.chosen.set( account , role ); else this.chosen.delete( account );
			changed();
		});
		return Build.make( "div" , "shell-ticked" , tick , row );
	},

	choose( accounts , isAll = false ) {
		this.chosen = new Map( accounts );
		this.isAll = isAll;
	},

	// drawBar has what can be done with those who are ticked.
	drawBar( bar , place , count , parts ) {
		const some = this.isAll ? count : this.chosen.size;
		const ticks = () => bar.parentElement.querySelectorAll( ".shell-ticked > input:not( :disabled )" );
		const all = count > 1 && Build.button( Text.get( some > 0 ? "everyone.none" : "everyone.all" , { count } ) , () => {
			const isOn = some === 0;
			for ( const tick of ticks() ) tick.checked = isOn;
			this.choose( [] , isOn );
			this.drawBar( bar , place , count , parts );
		});
		const change = some > 0 && Build.button( Text.get( "everyone.change" , { count: some } ) , () => Manage.enter( () => this.form( place , some , parts ) ) , "btn-primary" );
		bar.replaceChildren( ...all || change ? [ Build.buttons( ...[ change , all ].filter( Boolean ) ) ] : [] );
	},

	// form asks what happens to them.
	form( place , count , { groups , apps } ) {
		const who = this.isAll ? { filter: this.filter( place ) } : { accounts: [ ...this.chosen.keys() ] };
		const isHere = !this.isEverywhere;
		const mayLimit = PeopleList.isAtLeast( place.role , "instance-admin" );
		const kinds = [ "role" , "end" , apps.length > 0 && "app" , isHere && groups.length > 0 && "groups" , mayLimit && "limits" , "remove" ].filter( Boolean );
		const what = Build.select( kinds.map( ( kind ) => [ kind , Text.get( `everyone.do_${kind}` ) ] ) , "role" );
		const [ fields , seen ] = [ Build.make( "div" , "" ) , Build.make( "div" , "" ) ];
		let read;
		const draw = () => {
			const made = this.fieldsOf( what.value , place , { groups , apps } );
			read = made.read;
			fields.replaceChildren( ...made.fields );
			seen.replaceChildren();
		};
		what.addEventListener( "change" , draw );
		draw();
		// What was looked at is not what the fields say any more.
		fields.addEventListener( "input" , () => seen.replaceChildren() );
		fields.addEventListener( "change" , () => seen.replaceChildren() );
		const look = async () => {
			const input = { ...who , change: read() };
			seen.replaceChildren( this.preview( input , await Transport.send( "everyone.preview" , input ) , draw , look ) );
			seen.scrollIntoView( { block: "nearest" } );
		};
		const card = InstanceList.form( "" , Text.get( "everyone.look" ) , look , Build.field( Text.get( "everyone.what" ) , what ) , fields );
		return [ Text.get( "everyone.heading" , { count } ) , card , seen ];
	},

	fieldsOf( kind , place , { groups , apps } ) {
		if ( kind === "role" ) {
			const role = PeopleList.roles( place.role , "user" );
			return { fields: [ Build.field( Text.get( "instances.role" ) , role ) ] , read: () => ( { what: kind , role: role.value } ) };
		}
		if ( kind === "end" ) {
			const day = Build.input( "" , "date" );
			return { fields: [ Build.field( Text.get( "person.end" ) , day , Text.get( "person.end_help" ) ) ] , read: () => ( { what: kind , ends: day.value } ) };
		}
		if ( kind === "app" ) {
			const app = Build.select( apps.map( ( { id , name } ) => [ id , name ] ) , apps[ 0 ].id );
			const can = Build.select( [ [ "open" , Text.get( "everyone.can_open" ) ] , [ "shut" , Text.get( "everyone.cannot_open" ) ] ] , "open" );
			return { fields: [ Build.field( Text.get( "everyone.app" ) , app ) , Build.field( Text.get( "people.who_opens" ) , can , Text.get( "people.admins_can" ) ) ] , read: () => ( { what: kind , app: app.value , open: can.value === "open" } ) };
		}
		if ( kind === "groups" ) {
			const all = [ [ "" , Text.get( "everyone.no_group" ) ] , ...groups.map( ( { id , name } ) => [ id , name ] ) ];
			const [ out , into ] = [ Build.select( all ) , Build.select( all , groups[ 0 ].id ) ];
			return { fields: [ Build.field( Text.get( "everyone.out" ) , out ) , Build.field( Text.get( "everyone.into" ) , into , Text.get( "everyone.groups_help" ) ) ] , read: () => ( { what: kind , out: out.value , into: into.value } ) };
		}
		if ( kind === "limits" ) {
			const fields = Limits.fields( {} , {} );
			return { fields: [ Build.line( Text.get( "limits.help_many" ) , "mb-3" ) , fields.shown ] , read: () => ( { what: kind , limits: fields.read() } ) };
		}
		return { fields: [ Build.line( Text.get( "everyone.remove_help" ) , "mb-3" ) ] , read: () => ( { what: kind } ) };
	},

	// preview shows who will change and who will not, with the button that does it.
	preview( input , { will , not , hash } , draw , look ) {
		const label = ( { name , instance } ) => [ name ?? Text.get( "everyone.unknown" ) , this.isEverywhere && instance?.name ].filter( Boolean ).join( " · " );
		const { change } = input;
		const work = async () => {
			try {
				await this.finish( input , hash , will.map( ( { account } ) => account ) );
			} catch ( error ) {
				if ( error.code !== "changed" ) throw error;
				// Somebody changed one of them since, so the list is made anew.
				await look();
				Manage.tell( Text.get( "everyone.other_outcome" ) );
			}
		};
		const text = Text.get( `everyone.sure_${change.what === "remove" ? "remove" : "change"}` , { count: will.length } );
		const button = will.length > 0 && ( change.what === "remove" ? Build.button( text , async () => { if ( await Ask.show( text , Text.get( "everyone.remove_help" ) , text , Text.get( "ask.no" ) ) ) await work(); } , "btn-danger" ) : Build.button( text , work , "btn-primary" ) );
		const list = ( heading , all , row ) => all.length > 0 && Build.make( "div" , "shell-part-of" , Build.make( "h3" , "h6" , heading ) , Build.rows( all.map( row ) , "" ) );
		return Build.card( Text.get( "everyone.preview" ),
			list( Text.get( "everyone.will" , { count: will.length } ) , will , ( one ) => Build.row( { icon: "check2" , name: label( one ) } ) ),
			list( Text.get( "everyone.not" , { count: not.length } ) , not , ( one ) => Build.row( { icon: "dash" , name: label( one ) , details: [ Text.get( `everyone.why_${one.why}` ) ] } ) ),
			button && Build.buttons( button ),
		);
	},

	async finish( input , hash , accounts ) {
		const { change } = input;
		await Called.sure( null , accounts );
		if ( change.what === "groups" ) await Called.sure( null , [ change.out , change.into ].filter( Boolean ) );
		const { count , signs , left } = await Transport.send( "everyone.do" , { ...input , hash } );
		if ( change.what === "groups" ) this.past = { undo: [ ...this.past.undo , await this.sign( change , signs ) ] , redo: [] };
		else this.past = { undo: [] , redo: [] };
		if ( change.what === "remove" ) await Firsts.remove( accounts );
		Manage.leave( Text.get( left > 0 ? "everyone.done_left" : "everyone.done" , { count , left } ) );
	},

	// sign changes the groups here, because the host cannot. It gives how to take that back.
	async sign( { out , into } , signs ) {
		const steps = [];
		for ( const instance of new Set( signs.map( ( one ) => one.instance ) ) ) {
			const { items: members } = await Transport.send( "members.list" , { instance } );
			const roles = new Map( members.map( ( { id , role } ) => [ id , role ] ) );
			const accounts = signs.filter( ( one ) => one.instance === instance ).map( ( { account } ) => account );
			const changes = [
				out && { id: out , members: accounts.map( ( account ) => ( { account , can: null } ) ) },
				into && { id: into , members: accounts.map( ( account ) => ( { account , can: roles.get( account ) === "viewer" ? "read" : "change" } ) ) },
			].filter( Boolean );
			steps.push( { instance , changes: await this.changeGroups( instance , changes ) } );
		}
		return steps;
	},

	// changeGroups does changes of groups with the own account there, and gives those that take them back.
	async changeGroups( instance , changes ) {
		const { items } = await Transport.send( "accounts.list" );
		const own = items.find( ( one ) => one.instance.id === instance && !one.is_over );
		if ( !own ) throw new HostError( 403 , { code: "not_allowed" , message: Text.get( "invites.no_account" ) , source: "browser" } );
		const page = await Page.openAccount( own.id );
		const before = [];
		for ( const { id , members } of changes ) {
			const { items: there } = await Sharing.groupMembers( page , { id } );
			before.push( { id , members: members.map( ( { account } ) => {
				const { can = null , manages , until } = there.find( ( one ) => one.account === account ) ?? {};
				return { account , can , ...manages && { manages } , ...until && { until } };
			})});
		}
		await Sharing.changeGroups( page , changes );
		return before;
	},

	// one does a change for one account at once, for a button that says all there is to it.
	async one( account , change ) {
		const input = { accounts: [ account ] , change };
		const { will , not , hash } = await Transport.send( "everyone.preview" , input );
		if ( will.length === 0 ) throw new HostError( 403 , { code: "not_allowed" , message: Text.get( `everyone.why_${not[ 0 ].why}` ) , source: "browser" } );
		await Called.sure( null , [ account ] );
		return Transport.send( "everyone.do" , { ...input , hash } );
	},

	// undo takes back the last change of people, or makes it again.
	async undo( direction ) {
		const steps = this.past[ direction ].at( -1 );
		if ( steps ) {
			const back = [];
			for ( const { instance , changes } of steps ) back.push( { instance , changes: await this.changeGroups( instance , changes ) } );
			this.past[ direction ].pop();
			this.past[ direction === "undo" ? "redo" : "undo" ].push( back );
			const count = new Set( steps.flatMap( ( { changes } ) => changes.flatMap( ( { members } ) => members.map( ( { account } ) => account ) ) ) ).size;
			return { label: Text.get( "everyone.do_groups" ) , more: Text.get( "everyone.undone" , { count } ) };
		}
		const { what , count , passed } = await Transport.send( "everyone.undo" , { direction } );
		return { label: Text.get( `everyone.do_${what}` ) , more: [ Text.get( "everyone.undone" , { count } ) , passed > 0 && Text.get( "everyone.passed" , { count: passed } ) ].filter( Boolean ).join( " " ) };
	},
};
