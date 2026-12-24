// Whether everything on a screen fits, at the sizes of phones, a tablet and a computer.
import { expect } from "./fixtures.js";

export const SIZES = {
	"a small phone": { width: 320 , height: 568 , touch: true },
	"a phone": { width: 390 , height: 664 , touch: true },
	"a phone on its side": { width: 750 , height: 342 , touch: true },
	"a tablet": { width: 768 , height: 1024 , touch: true },
	"a computer": { width: 1280 , height: 800 , touch: false },
};
export const LONG = "Donaudampfschifffahrtsgesellschaftskapitänsmützenabzeichen";

// What a page has that needs a rule of its own, each as a selector: other elements that have to
// fit, columns beside each other that scroll sideways, the part of one that scrolls up and down,
// and menus that open over what is below them. This one is for a page with none of them.
const NOTHING = { also: "x-none" , column: "x-none" , scrolls: "x-none" , menu: "x-none" };

// problemsIn runs inside a page and gives a line for everything that does not fit.
function problemsIn( { touch , also , column , scrolls , menu } ) {
	const problems = [];
	const wide = document.documentElement.clientWidth;
	if ( document.documentElement.scrollWidth > wide ) problems.push( `it scrolls sideways, ${document.documentElement.scrollWidth} in ${wide}` );
	const dialog = document.querySelector( "dialog[open]" );
	for ( const element of ( dialog ?? document ).querySelectorAll( `a, button, summary, input, select, textarea, canvas, h1, h2, p, ${also}` ) ) {
		const box = element.getBoundingClientRect();
		if ( !element.checkVisibility() || !box.width ) continue;
		const name = `${element.tagName.toLowerCase()} ${element.id || element.className} "${( element.getAttribute( "aria-label" ) ?? element.textContent ).trim().slice( 0 , 30 )}"`;
		// The columns are beside each other and scroll, so there the column is the limit.
		const limit = element.closest( column )?.getBoundingClientRect() ?? { left: 0 , right: wide };
		if ( !element.closest( menu ) && ( box.left < limit.left - 0.5 || box.right > limit.right + 0.5 ) ) problems.push( `${name} sticks out, ${box.left} to ${box.right}` );
		if ( element.closest( menu ) && ( box.left < 0 || box.right > wide ) ) problems.push( `${name} is outside the window` );
		if ( !element.matches( "input, textarea, canvas" ) && element.scrollWidth > element.clientWidth + 1 && element.clientWidth ) problems.push( `${name} is cut off` );
		if ( !element.matches( "a, button, summary, input, select, textarea" ) ) continue;
		if ( touch && element.matches( "input:not([type=checkbox]), select, textarea" ) && parseFloat( getComputedStyle( element ).fontSize ) < 16 ) problems.push( `${name} makes an iPhone zoom in` );
		const target = element.matches( "[type=checkbox]" ) ? element.parentElement.getBoundingClientRect() : box;
		if ( touch && ( target.height < 24 || target.width < 24 ) ) problems.push( `${name} is too small for a finger, ${target.width} by ${target.height}` );
		const [ x , y ] = [ box.left + box.width / 2 , box.top + box.height / 2 ];
		const part = element.closest( scrolls )?.getBoundingClientRect() ?? { top: 0 , bottom: innerHeight };
		if ( x < 0 || x >= wide || y < Math.max( 0 , part.top ) || y >= Math.min( innerHeight , part.bottom ) ) continue;
		const top = document.elementFromPoint( x , y );
		// An open menu covers what is below it on purpose.
		if ( top && !element.contains( top ) && !top.contains( element ) && !top.closest( menu ) ) problems.push( `${name} is covered by ${top.tagName.toLowerCase()} ${top.id || top.className}` );
	}
	return problems;
}

// checkOf looks at the shell and at the page in its frame, and leaves a picture of both.
export const checkOf = ( page , info , touch , special = {} ) => async ( screen ) => {
	await page.screenshot( { path: info.outputPath( `${screen}.png` ) } );
	for ( const frame of page.frames() ) {
		expect.soft( await frame.evaluate( problemsIn , { ...NOTHING , ...special , touch } ) , `${screen}, ${frame === page.mainFrame() ? "the shell" : "the page"}` ).toEqual( [] );
	}
};
