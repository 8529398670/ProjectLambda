// A question over everything else, also over the page of an app.
const Ask = {
	turn: Promise.resolve(),
	finish: null,

	start() {
		document.getElementById( "ask-yes" ).addEventListener( "click" , () => this.close( true ) );
		document.getElementById( "ask-no" ).addEventListener( "click" , () => this.close( false ) );
		document.getElementById( "ask" ).addEventListener( "cancel" , ( event ) => {
			event.preventDefault();
			this.close( false );
		} );
	},

	// show asks one question at a time and gives true for yes. The keys go to no button at
	// first, because someone may be typing.
	show( heading , text , yes , no ) {
		const answer = this.turn.then( () => new Promise( ( resolve ) => {
			for ( const [ id , said ] of Object.entries( { heading , text , yes , no } ) ) document.getElementById( `ask-${id}` ).textContent = said;
			this.finish = resolve;
			document.getElementById( "ask" ).showModal();
			document.getElementById( "ask-heading" ).focus();
		} ) );
		this.turn = answer;
		return answer;
	},

	close( isYes = false ) {
		document.getElementById( "ask" ).close();
		this.finish?.( isYes );
		this.finish = null;
	},
};
