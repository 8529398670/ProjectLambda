// Counts the notes, and the words in them.
import { list } from "./list.js";

// Any page or lambda can write a doc, so a field can be missing or have another type.
const wordsIn = ( value ) => ( typeof value === "string" ? value.match( /\S+/g )?.length ?? 0 : 0 );

export default async () => {
	const notes = await list( "notes" );
	const words = notes.reduce( ( sum , { data } ) => sum + wordsIn( data.title ) + wordsIn( data.text ) , 0 );
	return { notes: notes.length , words };
};
