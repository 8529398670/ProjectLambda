// Counts the notes, and the words in them.
package main

import (
	"encoding/json"
	"errors"
	"log"
	"os"
	"strings"
)

// Note has what this lambda reads of a note. Any page or lambda can write a doc, so a field can
// be missing or have another type.
type Note struct {
	Title any `json:"title"`
	Text  any `json:"text"`
}

func wordsIn(value any) int {
	text, _ := value.(string)
	return len(strings.Fields(text))
}

func run(_ json.RawMessage, host *Host) (any, error) {
	notes, err := List[Note](host, "notes")
	if err != nil {
		return nil, err
	}
	words := 0
	for _, note := range notes {
		words += wordsIn(note.Data.Title) + wordsIn(note.Data.Text)
	}
	return map[string]int{"notes": len(notes), "words": words}, nil
}

func main() {
	var call struct {
		Input   json.RawMessage
		Context Host
	}
	if err := json.NewDecoder(os.Stdin).Decode(&call); err != nil {
		log.Fatal(err)
	}
	result, err := run(call.Input, &call.Context)
	answer := map[string]any{"result": result}
	var failure *Failure
	if errors.As(err, &failure) {
		answer = map[string]any{"error": failure}
	} else if err != nil {
		log.Fatal(err)
	}
	if err := json.NewEncoder(os.Stdout).Encode(answer); err != nil {
		log.Fatal(err)
	}
}
