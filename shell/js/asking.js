// Asking for something that one cannot open, and letting in whoever asked. The host says the same
// whether there is something at an address or not.
const Asking = {
	LONGEST: 500,

	// show is for an address of an app that opens nothing for whoever is here.
	show( link = location.origin + location.pathname ) {
		Screen.show( "nothing" );
		const place = document.getElementById( "nothing-ask" );
		place.replaceChildren( this.form( link , ( said ) => place.replaceChildren( said ) ) );
		place.hidden = false;
	},

	// offer is for a doc that a page could not find, if the address is the one of that doc.
	offer( page , id ) {
		if ( page !== Page.current || page.link || page.past || typeof id !== "string" || !page.view.split( "/" ).includes( id ) ) return;
		const path = location.pathname;
		const isThere = () => page === Page.current && location.pathname === path;
		if ( isThere() ) Notices.put( "asking" , Text.get( "asking.no_doc" ) , "asking.button" , () => {
			if ( isThere() ) this.open();
			Notices.put( "asking" , "" );
		} , () => Notices.put( "asking" , "" ) );
	},

	// open asks for what the page that is open is about.
	open() {
		const link = location.origin + location.pathname;
		const place = Build.make( "div" , "" );
		place.append( this.form( link , ( said ) => place.replaceChildren( said ) ) );
		Panel.show( Text.get( "asking.button" ) , place );
		return {};
	},

	form( link , done ) {
		const message = Object.assign( Build.area( "" , 3 ) , { maxLength: this.LONGEST , spellcheck: true } );
		message.classList.remove( "shell-code" );
		const button = Build.make( "button" , "btn btn-outline-secondary w-100" , Text.get( "asking.button" ) );
		const problem = Build.make( "p" , "text-danger mt-2 mb-0" );
		problem.setAttribute( "role" , "alert" );
		const form = Build.make( "form" , "" , Build.field( Text.get( "asking.message" ) , message , Text.get( "asking.help" ) ) , button , problem );
		form.addEventListener( "submit" , async ( event ) => {
			event.preventDefault();
			if ( button.disabled ) return;
			button.disabled = true;
			problem.textContent = "";
			try {
				await Transport.send( "asking.ask" , { link , message: message.value } );
				const said = Build.line( Text.get( "asking.sent" ) , "" );
				said.setAttribute( "role" , "status" );
				done( said );
			} catch ( error ) {
				problem.textContent = Screen.sayingOf( error );
			} finally {
				button.disabled = false;
			}
		});
		return form;
	},

	// Letting in.

	WHAT: {
		app: "asking.wants_app",
		doc: "asking.wants_doc",
		ended: "asking.wants_ended",
		place: "asking.wants_place",
	},

	row( { id , what , name , account , message , link , at , app , instance , groups , doc } ) {
		const letIn = ( text , group ) => Build.button( text , async () => {
			await Transport.send( "asking.let_in" , { id , ...group && { group } } );
			Manage.said = Text.get( "asking.is_in" , { name } );
			await Shell.open();
		} , group ? "btn-outline-secondary" : "btn-primary" );
		const buttons = {
			app: () => [ letIn( Text.get( "asking.let_in" ) ) , ...groups.map( ( group ) => letIn( Text.get( "asking.to_group" , { group: group.name } ) , group.id ) ) ],
			place: () => [ letIn( Text.get( "asking.let_in" ) ) ],
			ended: () => [ Build.button( Text.get( "attention.open" ) , () => PeopleList.open( instance.id , account ) ) ],
			doc: () => [ Build.button( Text.get( "asking.share" ) , () => this.share( link , doc ) , "btn-primary" ) ],
		}[ what ]();
		const drop = Build.button( Text.get( "asking.drop" ) , async () => {
			await Transport.send( "asking.drop" , { id } );
			await Shell.open();
		});
		return Build.row( { icon: "door-open" , name: Text.get( this.WHAT[ what ] , { name , app: app ?? "" , instance: instance.name } ) , details: [ message && Text.get( "asking.says" , { message } ) , [ instance.name , Build.time( at ) ].join( " · " ) ] , buttons: [ ...buttons , drop ] } );
	},

	// share opens the doc where it is, and who has it. Only a browser can share one.
	async share( link , { collection , id } ) {
		const { origin , pathname } = new URL( link , location.origin );
		if ( origin !== location.origin ) return location.assign( link );
		await Shell.visit( pathname );
		const page = Page.current;
		const found = page?.collections.find( ( { name } ) => name === collection );
		if ( found ) await SharingPanel.ofDoc( page , found , id );
	},
};
