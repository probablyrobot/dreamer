# The Dreamer manifesto

**You should be able to build the place where you work, while you work.**

Sometimes you can see a tool so clearly you forget it doesn't exist.

A map of dropped calls along a train line. A dial you
can turn while you listen to the result. A picture of what changed
between the last good run and this one, with the two commands that made
them still there, ready to run again.

You know exactly where that tool belongs on your screen. You might
need it for twenty minutes.

Twenty minutes ought to be enough reason to make it.

## Software can be clay

We spend years learning the shapes of other people's software. We learn
where the buttons are, which windows to keep open, which numbers to copy
from one into another. Eventually we stop noticing the little rituals
we perform to make our tools fit together.

An agent gives us a strange and wonderful opportunity. We can describe
one of those rituals and ask for a piece of software in its place.

> Every time a test fails, I lose the first useful line in the flood of
> output. Keep that line for me. Put it beside the tests. When I pick a
> failure, take me back to the terminal it came from.

Then you live with it for a minute. You realize the line you need is
usually *above* the failure. You ask for the five lines before it. You
make the pane narrower. You take away a button. You discover what you
wanted by using the thing you just made.

That's what we want for Dreamer. **Software should feel like clay in
your hands.** An agent can help you shape it while the problem is
still fresh, one question and one experiment at a time.

## What we inherit from tmux

Close your laptop. Take a train. Open it again. Somewhere, on a machine
you left running, a small rectangle of text has been filling up with
the results of your work.

tmux gave us that quiet independence between a program and the window
through which we visit it. Dreamer was born there. We kept the sessions,
the windows, the panes, the shell, and the ability to get back in with
an ordinary terminal.

Then we asked what else could live in a pane.

A conversation with an agent. A native application. A browser. A single
number big enough to read from across the room. And if one pane can be
an application, a whole window can be an instrument made of many parts.

## A conversation can leave a tool behind

Ask an agent how the experiment is going and you get an answer. Ask it
to build a way to tell and you get something you can keep looking at
long after the conversation ends.

A terminal prints a measurement. A collector picks it out. A graph
draws the next point. Beside it, a second view compares this run with
yesterday's. When something looks strange, you can ask the agent to
investigate. You can also reach into the shell and try an idea yourself.

Some of those parts share state. Others exchange a message at just the
right moment. Some have no reason to know about their neighbors. The
choice of what to connect, what to leave alone, and who may act belongs
to the person doing the work.

That is why Dreamer is both an **agentic workbench** and an **application
framework**. Agents can build and operate it. Programs can drive it
through an API. A person can sit down in front of it, see what is
happening, and take the next step.

## Give a tool the life it deserves

Some of the best software you will ever use will have one user and
will be gone by dinner.

Some will start that way and become the first thing a team opens every
morning. When people begin to rely on a tool, it deserves the care we
give production software. Give it tests. Make its permissions legible.
Make a broken connection look different from an empty result. Give it
a version, a way to share it, and a way back if an update goes wrong.

We want the distance between those two lives to be short. The little
app you made to answer a question can be the very app you polish,
package, and hand to someone else.

## Let the work choose the machine

An idea might begin on your laptop. The data might live on a machine
down the hall. The next experiment might need a rented GPU for an hour.

Put the computation where it belongs. Reach it over SSH. Let the host
keep its processes and stream the changing terminal and native views
back to the desktop in front of you. When the hour is up, keep the
results, the app, and the recipe for the workbench. Let the machine go.

The part worth carrying forward is often the way you found to see the
problem.

## An invitation

The next time you find yourself reaching for the same two windows,
copying the same lines, trying to hold a third thing in your head,
pause for a moment.

What would you put there if you could have exactly the tool you wanted?

Give that idea twenty minutes. Ask your agent to build it with you.

[Build your first workbench](build-an-environment.md) ·
[Get started with Dreamer](getting-started.md) ·
[Explore the framework](apps.md)
