// The screens over a page that show who has a doc and who is in a group. The person decides here
// themself, so nothing asks again whether the app may share.
const SharingPanel = {
	page: null,

	start() {
		document.getElementById( "bar-groups" ).addEventListener( "click" , () => { if ( Page.current ) this.groups( Page.current ); } );
	},

	// open shows a view until somebody closes it.
	async open( page , draw ) {
		if ( !Page.isShown( page ) || page.past ) throw Docs.failure( 409 , "in_the_past" , Text.get( "history.in_the_past" ) );
		this.page = page;
		await this.show( draw );
		// A page can open it, and so choose when.
		Screen.rest( document.getElementById( "sharing-list" ) );
		const dialog = document.getElementById( "sharing" );
		if ( !dialog.isOpen ) await dialog.show();
		return {};
	},

	close() {
		this.page = null;
		document.getElementById( "sharing" ).close();
	},

	// show draws a view. `draw` gives its heading and what is in it.
	async show( draw ) {
		const { page } = this;
		const [ heading , ...inside ] = await draw();
		if ( page !== this.page ) return;
		this.draw = draw;
		document.getElementById( "sharing-heading" ).textContent = heading;
		document.getElementById( "sharing-problem" ).textContent = "";
		document.getElementById( "sharing-list" ).replaceChildren( ...inside.filter( Boolean ) );
	},

	// run does something and shows the view again as it is then, or another one. If the work gives
	// "close", there is nothing left to show.
	async run( button , work , next = this.draw ) {
		const problem = document.getElementById( "sharing-problem" );
		if ( button.disabled ) return;
		button.disabled = true;
		problem.textContent = "";
		try {
			if ( await work() === "close" ) this.close(); else await this.show( next );
		} catch ( error ) {
			problem.textContent = Screen.sayingOf( error );
		} finally {
			button.disabled = false;
		}
	},

	button( text , work , next , look = "btn-outline-secondary" ) {
		const button = Build.make( "button" , `btn ${look}` , text );
		button.type = "button";
		button.addEventListener( "click" , () => this.run( button , work , next ) );
		return button;
	},

	rights( value , withManages ) {
		const all = [ ...ListText.RIGHTS , ...withManages ? [ "manages" ] : [] ];
		return Build.select( all.map( ( right ) => [ right , Text.get( `sharing.can_${right}` ) ] ) , value );
	},

	// change is what a choice of rights makes of a member.
	changeOf( { account , group , until } , right ) {
		const who = account ? { account } : { group };
		if ( right === "manages" ) return { ...who , can: "change" , manages: true };
		return { ...who , can: right , ...until && { until } };
	},

	// members shows who is there. `save` gets what is different, and is missing for whoever can
	// change nothing.
	members( members , owner , save ) {
		// Lists go on naming an account that was merged into this one.
		const isMe = ( account ) => Trust.isSelf( this.page.me.id , account );
		const rows = members.map( ( member ) => {
			const { account , group , name , can , manages , until } = member;
			const right = manages ? "manages" : can;
			const isFixed = !save || isMe( account ) || account === owner;
			const details = [
				account === owner ? Text.get( "sharing.owner" ) : isFixed && Text.get( `sharing.can_${right}` ),
				group && Text.get( "sharing.count" , { count: member.count } ),
				until && Text.get( "sharing.until" , { time: Build.time( until ) } ),
				member.is_waiting && Text.get( "sharing.waiting" ),
			];
			const row = Build.row( { icon: group ? "people" : "person" , name: isMe( account ) ? Text.get( "sharing.you" , { name } ) : name , details , problem: member.is_unchecked && Text.get( "sharing.not_checked" ) } );
			if ( isFixed ) return row;
			const select = this.rights( right , Boolean( account ) );
			select.setAttribute( "aria-label" , Text.get( "sharing.can" , { name } ) );
			select.addEventListener( "change" , () => this.run( select , () => save( [ this.changeOf( member , select.value ) ] ) ) );
			const off = this.button( Text.get( "sharing.remove" ) , () => save( [ { ...account ? { account } : { group } , can: null } ] ) );
			off.setAttribute( "aria-label" , Text.get( "sharing.remove_one" , { name } ) );
			row.append( Build.make( "div" , "shell-row-buttons" , select , off ) );
			return row;
		});
		return Build.rows( rows , "" );
	},

	// adding is where somebody else is chosen.
	adding( save , { withGroups , there } ) {
		const people = Build.make( "host-people" );
		people.setAttribute( "label" , Text.get( "sharing.add" ) );
		people.find = async ( text ) => {
			const { items } = await Sharing.find( this.page , { text } );
			return items.filter( ( { id , kind } ) => !there.has( id ) && ( withGroups || kind === "person" ) );
		};
		const select = this.rights( "change" , !withGroups );
		const until = Build.input( "" , "date" );
		const add = this.button( Text.get( "sharing.share" ) , () => {
			const ends = until.value && { until: this.endOf( until ) };
			const right = select.value === "manages" ? { can: "change" , manages: true } : { can: select.value , ...ends };
			if ( people.value.length === 0 ) throw Docs.failure( 400 , "bad_input" , Text.get( "sharing.nobody" ) );
			return save( people.value.map( ( { id , kind } ) => kind === "group" ? { group: id , can: right.can , ...ends } : { account: id , ...right } ) );
		} , undefined , "btn-primary" );
		return Build.make( "div" , "shell-part-of" , people , Build.make( "div" , "shell-filter has-help" , Build.field( Text.get( "sharing.right" ) , select ) , Build.field( Text.get( "sharing.ends" ) , until , Text.get( "sharing.ends_help" ) ) ) , Build.buttons( add ) );
	},

	// Views.

	ofDoc( page , collection , id ) {
		// What was made here, for as long as the panel is open.
		const made = { address: "" };
		const draw = async () => {
			const { owner , manages , members } = await Sharing.access( page , collection , id );
			const isOwner = owner.account === page.me.id;
			const isOnIt = members.some( ( { account } ) => Trust.isSelf( page.me.id , account ) );
			const save = manages && collection.access === "write" && ( async ( changes ) => Sharing.change( page , await Sharing.open( page ) , collection , id , changes , { action_id: Transport.newId() } , true ) );
			const there = new Set( members.map( ( { account , group } ) => account ?? group ) );
			const { items: links } = await Links.list( page , { collection: collection.name , id } );
			const others = members.filter( ( { account , is_waiting } ) => account && !Trust.isSelf( page.me.id , account ) && !is_waiting );
			return [
				Text.get( "sharing.heading" ),
				this.members( members , owner.account , save ),
				save && this.adding( save , { withGroups: true , there } ),
				( links.length > 0 || save ) && this.links( page , links , save && ( async ( ends ) => { made.address = ( await Links.make( page , { collection: collection.name , id , ends } , { action_id: Transport.newId() } , "" , true ) ).address; } ) , made ),
				save && isOwner && others.length > 0 && this.giving( page , collection , id , others ),
				Build.buttons(
					!isOwner && isOnIt && collection.access === "write" && this.button( Text.get( "sharing.leave" ) , async () => { await Sharing.leave( page , collection , id ); return "close"; } ),
					this.button( Text.get( "sharing.groups" ) , () => {} , () => this.drawGroups( page ) ),
				),
			];
		};
		return this.open( page , draw );
	},

	giving( page , collection , id , others ) {
		const to = Build.select( others.map( ( { account , name } ) => [ account , name ] ) , others[ 0 ].account );
		let keep = true;
		const give = this.button( Text.get( "sharing.give" ) , async () => {
			await Sharing.give( page , collection , id , { account: to.value , keep } , { action_id: Transport.newId() } , true );
			return keep ? "" : "close";
		});
		return Build.more( Text.get( "sharing.give_heading" ) , Build.field( Text.get( "sharing.give_to" ) , to ) , Build.check( Text.get( "sharing.keep" ) , true , ( isOn ) => { keep = isOn; } ) , Build.buttons( give ) );
	},

	// links shows who made one, so that everybody knows who else can look at this. `make` is there
	// for whoever can make one.
	links( page , links , make , { address = "" } = {} ) {
		const rows = links.map( ( { id , kind , name , made , ends , works } ) => {
			const row = Build.row( { icon: "link-45deg" , name: Text.get( `links.${kind}` ) , details: [ Text.get( "links.by" , { name } ) , Build.time( made ) , ends && Text.get( "sharing.until" , { time: Build.time( ends ) } ) ] , problem: !works && Text.get( "links.ended_mark" ) } );
			const stop = this.button( Text.get( "links.stop" ) , () => Links.stop( page , { id } ) );
			stop.setAttribute( "aria-label" , Text.get( "links.stop_one" , { name } ) );
			row.append( Build.make( "div" , "shell-row-buttons" , stop ) );
			return row;
		});
		const parts = [ Build.make( "h3" , "h6 mt-4" , Text.get( "links.heading" ) ) , Build.line( Text.get( "links.help" ) ) , rows.length > 0 && Build.rows( rows , "" ) ];
		if ( address ) {
			const shown = Build.input( address );
			shown.readOnly = true;
			shown.id = "links-address";
			const copy = Build.make( "button" , "btn btn-primary" , Text.get( "account.copy" ) );
			copy.type = "button";
			copy.addEventListener( "click" , () => Screen.copy( copy , address , shown ) );
			parts.push( Build.field( Text.get( "links.address" ) , shown , Text.get( "links.once" ) ) , Build.buttons( copy ) );
		}
		if ( make ) {
			const until = Build.input( "" , "date" );
			const button = this.button( Text.get( "links.make_view" ) , () => make( this.endOf( until ) ) );
			parts.push( Build.more( Text.get( "links.make_heading" ) , Build.line( Text.get( "links.make_help" ) ) , Build.field( Text.get( "links.ends" ) , until , Text.get( "sharing.ends_help" ) ) , Build.buttons( button ) ) );
		}
		return Build.make( "div" , "" , ...parts.filter( Boolean ) );
	},

	// endOf gives the end of the day in a field, or nothing.
	endOf( until ) {
		return until.value ? new Date( `${until.value}T23:59:59` ).toISOString().replace( /\.\d+Z$/ , "Z" ) : undefined;
	},

	groups( page ) {
		return this.open( page , () => this.drawGroups( page ) );
	},

	ofGroup( page , id ) {
		return this.open( page , () => this.drawGroup( page , id ) );
	},

	async drawGroups( page ) {
		const { items } = await Sharing.groups( page );
		const rows = items.map( ( { id , name , members } ) => Build.row( { icon: "people" , name , details: [ Text.get( "sharing.count" , { count: members } ) ] , open: () => this.show( () => this.drawGroup( page , id ) ) } ) );
		const name = Build.input();
		name.maxLength = 100;
		let made = null;
		const make = this.button( Text.get( "sharing.make" ) , async () => { made = await Sharing.makeGroup( page , { name: name.value , members: [] } , true ); } , () => this.drawGroup( page , made.id ) , "btn-primary" );
		return [
			Text.get( "sharing.groups" ),
			Build.rows( rows , Text.get( "sharing.no_groups" ) ),
			page.me.role !== "viewer" && Build.make( "div" , "shell-part-of" , Build.field( Text.get( "sharing.new_group" ) , name , Text.get( "sharing.name_help" ) ) , Build.buttons( make ) ),
		];
	},

	async drawGroup( page , id ) {
		const { items } = await Sharing.groups( page );
		const group = items.find( ( one ) => one.id === id );
		if ( !group ) throw Docs.failure( 404 , "not_found" , "There is no such group." );
		const { items: members } = await Sharing.groupMembers( page , { id } );
		const { items: links } = await Links.list( page , { group: id } );
		const back = () => this.drawGroups( page );
		const keys = await Sharing.keysOf( page , id );
		const isMine = group.manages && !group.is_everyone;
		const save = isMine && ( ( changes ) => Sharing.changeGroup( page , { id , members: changes } , true ) );
		const name = Build.input( group.name );
		name.maxLength = 100;
		const there = new Set( members.map( ( { account } ) => account ) );
		const joined = isMine ? await GroupMerge.joined( page , id ) : [];
		return [
			group.name,
			this.members( members , null , save ),
			group.is_everyone && Build.line( Text.get( "sharing.everyone_help" ) , "mt-3" ),
			keys.names.length > 0 && Build.line( Text.get( "sharing.keys" , { names: Sharing.join( keys.names ) } ) , "mt-3" ),
			keys.isShut && Build.line( Text.get( "sharing.no_keys" ) , "mt-3" ),
			save && this.adding( save , { withGroups: false , there } ),
			links.length > 0 && this.links( page , links ),
			...joined.length > 0 ? GroupMerge.rows( page , joined ) : [],
			isMine && joined.length === 0 && items.some( ( one ) => one.id !== id && one.manages && !one.is_everyone ) && Build.more( Text.get( "group_merge.heading" ) , ...GroupMerge.field( page , group , items ) ),
			isMine && Build.more( Text.get( "sharing.settings" ) , Build.field( Text.get( "sharing.name" ) , name ) , Build.buttons(
				this.button( Text.get( keys.isShut ? "sharing.allow_keys" : "sharing.refuse_keys" ) , () => Sharing.allowKeys( page , id , keys.isShut ) ),
				this.button( Text.get( "editor.save" ) , () => Sharing.renameGroup( page , { id , name: name.value } , true ) ),
				this.button( Text.get( "sharing.delete" ) , async () => {
					if ( await Ask.show( group.name , Text.get( "sharing.delete_question" ) , Text.get( "sharing.delete" ) , Text.get( "ask.no" ) ) ) await Sharing.deleteGroup( page , { id } , true );
				} , back , "btn-outline-danger" ),
			)),
			Build.buttons(
				this.button( Text.get( "sharing.all_groups" ) , () => {} , back ),
				!group.is_everyone && this.button( Text.get( "sharing.leave_group" ) , () => Sharing.leaveGroup( page , { id } , true ) , back ),
			),
		];
	},
};
