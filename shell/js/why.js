// Why somebody cannot open an app or a link, on their page. The host asks what it asks for a real
// request, and says the first thing that is in the way.
const Why = {
	card( one ) {
		const app = Build.select( [ [ "" , Text.get( "why.by_link" ) ] , ...one.apps.map( ( { id , name } ) => [ id , name ] ) ] , one.apps[ 0 ]?.id ?? "" );
		const link = Build.input( "" , "url" );
		const field = Build.field( Text.get( "why.link" ) , link , Text.get( "why.link_help" ) );
		const said = Build.make( "div" , "" );
		const isLink = () => app.value === "";
		field.hidden = !isLink();
		app.addEventListener( "change" , () => {
			field.hidden = !isLink();
			said.replaceChildren();
		});
		const card = InstanceList.form( Text.get( "why.heading" ) , Text.get( "why.look" ) , async () => {
			if ( isLink() && link.value.trim() === "" ) return link.focus();
			const found = await Transport.send( "why.look" , { account: one.id , ...isLink() ? { link: link.value.trim() } : { app: app.value } } );
			said.replaceChildren( ...this.answer( one , found ) );
		} , Build.field( Text.get( "why.what" ) , app ) , field );
		// The browser would not take an address without its start.
		card.querySelector( "form" ).noValidate = true;
		card.querySelector( ".card-body" ).append( said );
		return card;
	},

	// answer has the reason and, where the caller has the right, the button that fixes it.
	answer( one , { why , name , app , owner } ) {
		const text = Text.get( `why.${why}` , { name: one.name , app: name ?? "" , owner: owner ?? "" } );
		const line = Build.line( text , "mt-3" );
		line.setAttribute( "role" , "status" );
		const fix = one.may_change && {
			off: [ "why.open_it" , () => Everyone.one( one.id , { what: "app" , app , open: true } ) ],
			limited: [ "why.open_it" , () => Everyone.one( one.id , { what: "app" , app , open: true } ) ],
			place_ended: [ "why.no_end" , () => Everyone.one( one.id , { what: "end" , ends: "" } ) ],
		}[ why ];
		if ( !fix ) return [ line ];
		return [ line , Build.buttons( Build.button( Text.get( fix[ 0 ] ) , async () => {
			await fix[ 1 ]();
			Manage.leave( Text.get( "editor.saved" ) );
		} , "btn-primary" ) ) ];
	},
};
