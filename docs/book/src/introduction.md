# Introduction

I'm building tapeout during Code Olympics Winter 2026, a 72-hour competition that ran from 18 to 21 December 2026. You type a boolean formula. tapeout turns it into gates, places them on a grid, draws the wires, checks the drawing against its wiring rules and against your formula, and then works out the smallest set of test inputs that catches every stuck wire that can change the answer.

This book is my build journal. Each chapter covers one stage, explains the chip-design idea behind it from scratch, and walks through the code that ships. The code is pulled from the repository itself, so what you read here is what runs.
