// The part of the Host screen about ProjectPortal. Only an app that is packed with it has this.
const Portal = {
	// card can have something at its end that is shown only once.
	async card( ...once ) {
		const { ends , lets_in } = await Transport.send( "portal.show" );
		const letsIn = Build.check( Text.get( "portal.let_in" ) , lets_in , async ( isOn ) => {
			if ( ends ) await Transport.send( "portal.let_in" , { on: isOn } ).catch( ( error ) => { Screen.explain( error ); input.checked = !isOn; } );
		} );
		const input = letsIn.querySelector( "input" );
		const days = Build.select( [ 30 , 90 , 365 ].map( ( days ) => [ String( days ) , Text.get( "portal.days_choice" , { days } ) ] ) , "365" );
		const connect = async () => {
			const { key } = await Transport.send( "portal.connect" , { days: Number( days.value ) , lets_in: input.checked } );
			const made = Build.make( "div" , "alert alert-success mt-3 mb-0" , Build.make( "p" , "" , Text.get( "portal.made" ) ) , this.shown( "portal.address" , location.origin ) , this.shown( "portal.key" , key ) );
			made.setAttribute( "role" , "status" );
			card.replaceWith( await this.card( made ) );
		};
		const isOver = ends && new Date( ends ) <= new Date();
		const card = Build.card( Text.get( "portal.heading" ),
			Build.line( Text.get( "portal.help" ) , "" ),
			ends && Build.line( Text.get( isOver ? "portal.ended" : "portal.until" , { time: Build.time( ends ) } ) , "mt-2" ),
			Build.make( "div" , "mt-3" , letsIn , Build.line( Text.get( "portal.let_in_help" ) ) ),
			Build.make( "div" , "mt-3" , Build.field( Text.get( "portal.days" ) , days ) ),
			Build.buttons( ends ? Devices.button( "portal.replace" , connect ) : Build.button( Text.get( "portal.connect" ) , connect ),
				ends && Devices.button( "portal.disconnect" , async () => {
					await Transport.send( "portal.disconnect" );
					await Shell.open();
				} ) ),
			...once,
		);
		return card;
	},

	// shown is a text to take along.
	shown( name , text ) {
		const field = Build.input( text );
		field.readOnly = true;
		const copy = Build.button( Text.get( "account.copy" ) , () => Screen.copy( copy , text , field ) );
		return Build.make( "div" , "mb-3" , Build.field( Text.get( name ) , field ) , Build.buttons( copy ) );
	},
};

Usage.more.push( () => Portal.card() );
