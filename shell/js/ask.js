// A question or a message over everything else, also over the page of an app.
const Ask = {
	turn: Promise.resolve(),
	finish: null,

	// How long the buttons do nothing at first. A page can choose when it is asked, and so
	// put a button under a press that was meant for something else.
	REST: 700,
	resting: 0,

	start() {
		document.getElementById( "ask-yes" ).addEventListener( "click" , () => this.close( true ) );
		document.getElementById( "ask-no" ).addEventListener( "click" , () => this.close( false ) );
		document.getElementById( "ask-input" ).addEventListener( "keydown" , ( event ) => {
			if ( event.key === "Enter" && !event.isComposing ) document.getElementById( "ask-yes" ).click();
		} );
		document.getElementById( "ask" ).addEventListener( "cancel" , ( event ) => {
			event.preventDefault();
			this.close( false );
		} );
	},

	// show asks one question at a time and gives true for yes. The keys go to no button at
	// first, because someone may be typing. Without a text for no, there is only one button.
	// With a value, there is a field with it, and the answer is what is in it then, or null
	// for no. `isWanted` says whether the question still counts when its turn comes.
	show( heading , text , yes , no , { value , isWanted = () => true } = {} ) {
		const answer = this.turn.then( () => new Promise( ( resolve ) => {
			const hasField = value !== undefined;
			if ( !isWanted() ) return resolve( hasField ? null : false );
			for ( const [ id , said ] of Object.entries( { heading , text , yes , no } ) ) document.getElementById( `ask-${id}` ).textContent = said;
			document.getElementById( "ask-no" ).hidden = no === "";
			const input = document.getElementById( "ask-input" );
			input.hidden = !hasField;
			input.value = value ?? "";
			this.finish = ( isYes ) => resolve( !hasField ? isYes : isYes ? input.value : null );
			this.rest( true );
			this.resting = setTimeout( () => this.rest( false ) , this.REST );
			document.getElementById( "ask" ).showModal();
			document.getElementById( hasField ? "ask-input" : "ask-heading" ).focus();
		} ) );
		this.turn = answer;
		return answer;
	},

	rest( isResting ) {
		for ( const id of [ "ask-yes" , "ask-no" ] ) document.getElementById( id ).disabled = isResting;
	},

	close( isYes = false ) {
		clearTimeout( this.resting );
		document.getElementById( "ask" ).close();
		this.finish?.( isYes );
		this.finish = null;
	},
};
