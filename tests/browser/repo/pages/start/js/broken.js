// Mistakes that nothing in the page catches.
export function fail( text ) {
	setTimeout( () => { throw new TypeError( `${text} in ${import.meta.url}` ); } );
}

export function reject( text ) {
	Promise.reject( new RangeError( text ) );
}
